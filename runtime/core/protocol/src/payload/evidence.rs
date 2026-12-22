//! Length-bounded kernel evidence with stable CRAB tags.

use super::{Error, Reader, Result, Writer, blob, blob_out, count, list, optional, wire};
use commonfabric_core_kernel::*;

pub trait Binary: Sized {
    fn read(input: &mut Reader) -> Result<Self>;
    fn write(&self, out: &mut Writer) -> Result<()>;
}

pub fn decode<T: Binary>(read: &mut Reader) -> Result<T> {
    let bytes = blob(read)?;
    if bytes.len() > wire::MAX_POLICY_BYTES {
        return Err(Error::Limit);
    }
    let mut input = Reader::payload(bytes);
    let value = T::read(&mut input)?;
    input.finish()?;
    Ok(value)
}

pub fn encode(out: &mut Writer, value: &impl Binary) -> Result<()> {
    let mut body = Writer::payload();
    value.write(&mut body)?;
    let bytes = body.finish();
    if bytes.len() > wire::MAX_POLICY_BYTES {
        return Err(Error::Limit);
    }
    blob_out(out, &bytes)
}

impl Binary for String {
    fn read(input: &mut Reader) -> Result<Self> {
        String::from_utf16(&wire::text(input.text_bytes()?)).map_err(|_| Error::Encoding)
    }
    fn write(&self, out: &mut Writer) -> Result<()> {
        out.text(&self.encode_utf16().collect::<Vec<_>>())
    }
}

impl Binary for u64 {
    fn read(input: &mut Reader) -> Result<Self> {
        input.u64()
    }
    fn write(&self, out: &mut Writer) -> Result<()> {
        out.u64(*self)
    }
}

impl Binary for bool {
    fn read(input: &mut Reader) -> Result<Self> {
        match input.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::Encoding),
        }
    }
    fn write(&self, out: &mut Writer) -> Result<()> {
        out.byte(u8::from(*self))
    }
}

impl<T: Binary> Binary for Vec<T> {
    fn read(input: &mut Reader) -> Result<Self> {
        list(input, T::read)
    }
    fn write(&self, out: &mut Writer) -> Result<()> {
        count(out, self.len())?;
        self.iter().try_for_each(|v| v.write(out))
    }
}

impl<T: Binary> Binary for Option<T> {
    fn read(input: &mut Reader) -> Result<Self> {
        optional(input, T::read)
    }
    fn write(&self, out: &mut Writer) -> Result<()> {
        out.byte(u8::from(self.is_some()))?;
        if let Some(value) = self {
            value.write(out)?;
        }
        Ok(())
    }
}

macro_rules! fields {
    ($ty:ty { $($field:ident),+ }) => {
        impl Binary for $ty {
            fn read(input:&mut Reader)->Result<Self>{
                Ok(Self{$($field:Binary::read(input)?),+})
            }
            fn write(&self,out:&mut Writer)->Result<()>{
                $(self.$field.write(out)?;)+
                Ok(())
            }
        }
    }
}

macro_rules! variants {
    ($ty:ty { $($tag:literal => $variant:ident { $($field:ident),+ }),+ }) => {
        impl Binary for $ty {
            fn read(input:&mut Reader)->Result<Self>{
                match input.byte()? {
                    $($tag=>Ok(Self::$variant{$($field:Binary::read(input)?),+}),)+
                    _=>Err(Error::Encoding),
                }
            }
            fn write(&self,out:&mut Writer)->Result<()>{
                match self {
                    $(Self::$variant{$($field),+}=>{
                        out.byte($tag)?;
                        $($field.write(out)?;)+
                    })+
                }
                Ok(())
            }
        }
    }
}

fields!(Label {
    confidentiality,
    integrity
});
fields!(PinnedSource { url, commit_sha });
fields!(PinnedSourcePattern { url, commit_sha });
variants!(RuntimeEnvironment{
    0=>Local{device_id,platform,app_id,attestation},
    1=>Confidential{tee,provider,image_hash,attestation},
    2=>Server{operator,image_hash,attestation}
});
// RULING-PENDING(LABEL-102) URL and tool receipts have distinct tags.
variants!(ExternalIngest{
    0=>Channel{channel,audience,received_at,value_digest},
    1=>Fetch{kind,pinned_source,received_at,value_digest},
    2=>UrlFetch{url,final_url,received_at,value_digest},
    3=>Tool{skill,endpoint,audience,received_at,value_digest}
});
variants!(IntegrityPattern{
    0=>PolicyCertified{policy_id,enforcer},
    1=>AuthoredBy{sender,message_id},
    2=>ExternalIngest{channel,audience,kind,pinned_source,received_at,value_digest},
    3=>RuntimeImage{image_hash},
    4=>Concept{uri},
    5=>RepresentsPrincipal{subject},
    6=>AuthoredFor{principal}
});

impl Binary for IngestKind {
    fn read(input: &mut Reader) -> Result<Self> {
        match input.byte()? {
            0 => Ok(Self::Fetch),
            _ => Err(Error::Encoding),
        }
    }
    fn write(&self, out: &mut Writer) -> Result<()> {
        match self {
            Self::Fetch => out.byte(0),
        }
    }
}

impl Binary for Atom {
    fn read(input: &mut Reader) -> Result<Self> {
        Ok(match input.byte()? {
            0 => Self::User(String::read(input)?),
            1 => Self::Service(String::read(input)?),
            2 => Self::DisplayableToUser(String::read(input)?),
            3 => Self::Expires(input.u64()?),
            4 => Self::Ttl(input.u64()?),
            6 => Self::Redacted {
                digest: input.fixed()?,
            },
            5 => Self::Runtime {
                environment: Binary::read(input)?,
            },
            7 => {
                let class = String::read(input)?;
                let subject = String::read(input)?;
                let pairs = list(input, |input| {
                    Ok((String::read(input)?, String::read(input)?))
                })?;
                // One canonical encoding: names ascend and none repeats.
                if !pairs.windows(2).all(|pair| pair[0].0 < pair[1].0) {
                    return Err(Error::Encoding);
                }
                Self::Resource {
                    class,
                    subject,
                    scope: pairs.into_iter().collect(),
                }
            }
            8 => Self::Caveat {
                kind: String::read(input)?,
                source: match input.byte()? {
                    0 => CaveatSource::WebPage(String::read(input)?),
                    _ => return Err(Error::Encoding),
                },
            },
            _ => return Err(Error::Encoding),
        })
    }
    fn write(&self, out: &mut Writer) -> Result<()> {
        match self {
            Self::Resource {
                class,
                subject,
                scope,
            } => {
                out.byte(7)?;
                class.write(out)?;
                subject.write(out)?;
                count(out, scope.len())?;
                scope.iter().try_for_each(|(name, value)| {
                    name.write(out)?;
                    value.write(out)
                })
            }
            Self::Caveat {
                kind,
                source: CaveatSource::WebPage(page),
            } => {
                out.byte(8)?;
                kind.write(out)?;
                out.byte(0)?;
                page.write(out)
            }
            Self::ModulePolicy(_) | Self::CustodySeal | Self::SpaceReader { .. } => {
                Err(Error::Encoding)
            }
            Self::Redacted { digest } => {
                out.byte(6)?;
                out.bytes(digest)
            }
            Self::User(s) => {
                out.byte(0)?;
                s.write(out)
            }
            Self::Service(s) => {
                out.byte(1)?;
                s.write(out)
            }
            Self::DisplayableToUser(s) => {
                out.byte(2)?;
                s.write(out)
            }
            Self::Expires(t) => {
                out.byte(3)?;
                out.u64(*t)
            }
            Self::Ttl(t) => {
                out.byte(4)?;
                out.u64(*t)
            }
            Self::Runtime { environment } => {
                out.byte(5)?;
                environment.write(out)
            }
        }
    }
}

impl Binary for IntegrityAtom {
    fn read(input: &mut Reader) -> Result<Self> {
        Ok(match input.byte()? {
            0 => Self::PolicyCertified {
                policy_id: Binary::read(input)?,
                enforcer: Binary::read(input)?,
            },
            1 => Self::AuthoredBy {
                sender: Binary::read(input)?,
                message_id: Binary::read(input)?,
            },
            2 => Self::ExternalIngest(Binary::read(input)?),
            4 => Self::RepresentsPrincipal {
                subject: Binary::read(input)?,
            },
            3 => Self::RuntimeImage {
                image_hash: Binary::read(input)?,
            },
            5 => Self::AuthoredFor {
                principal: Binary::read(input)?,
                delegate: Binary::read(input)?,
            },
            6 => Self::NetworkProvenance {
                host: Binary::read(input)?,
                tls: Binary::read(input)?,
                code_hash: Binary::read(input)?,
            },
            _ => return Err(Error::Encoding),
        })
    }
    fn write(&self, out: &mut Writer) -> Result<()> {
        match self {
            // RULING-PENDING(LABEL-101) Influence stays inside the trusted harness.
            #[cfg(not(target_arch = "wasm32"))]
            Self::PromptSlotInfluence(_) => Err(Error::Encoding),
            Self::TransformedBy(_) => Err(Error::Encoding),
            // A release's evidence stays inside the trusted harness.
            Self::ReleaseDecided { .. }
            | Self::AnswerReleased { .. }
            | Self::NeedReleased { .. }
            | Self::FetchPromptCovered { .. }
            | Self::Generalized { .. } => Err(Error::Encoding),
            Self::PolicyCertified {
                policy_id,
                enforcer,
            } => {
                out.byte(0)?;
                policy_id.write(out)?;
                enforcer.write(out)
            }
            Self::AuthoredBy { sender, message_id } => {
                out.byte(1)?;
                sender.write(out)?;
                message_id.write(out)
            }
            Self::ExternalIngest(ingest) => {
                out.byte(2)?;
                ingest.write(out)
            }
            Self::RepresentsPrincipal { subject } => {
                out.byte(4)?;
                subject.write(out)
            }
            Self::RuntimeImage { image_hash } => {
                out.byte(3)?;
                image_hash.write(out)
            }
            Self::AuthoredFor {
                principal,
                delegate,
            } => {
                out.byte(5)?;
                principal.write(out)?;
                delegate.write(out)
            }
            Self::NetworkProvenance {
                host,
                tls,
                code_hash,
            } => {
                out.byte(6)?;
                host.write(out)?;
                tls.write(out)?;
                code_hash.write(out)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_and_caveat_atoms_round_trip_and_scopes_have_one_encoding() {
        let resource = Atom::Resource {
            class: "web-account-data".into(),
            subject: "did:key:ada".into(),
            scope: [
                ("browsingScope".to_string(), "s".to_string()),
                ("site".to_string(), "https://shop.example".to_string()),
            ]
            .into(),
        };
        let caveat = Atom::Caveat {
            kind: "https://commonfabric.org/cfc/concepts/prompt-influence".into(),
            source: CaveatSource::WebPage("https://shop.example".into()),
        };
        let label = Label {
            confidentiality: vec![
                vec![Atom::User("did:key:ada".into()), resource],
                vec![caveat],
            ],
            integrity: vec![],
        };
        let mut output = Writer::payload();
        encode(&mut output, &label).unwrap();
        let bytes = output.finish();
        assert_eq!(
            decode::<Label>(&mut Reader::payload(&bytes)).unwrap(),
            label
        );

        let mut swapped = Writer::payload();
        swapped.byte(7).unwrap();
        for text in ["web-account-data", "did:key:ada"] {
            text.to_string().write(&mut swapped).unwrap();
        }
        count(&mut swapped, 2).unwrap();
        for text in ["site", "https://shop.example", "browsingScope", "s"] {
            text.to_string().write(&mut swapped).unwrap();
        }
        assert!(matches!(
            Atom::read(&mut Reader::payload(&swapped.finish())),
            Err(Error::Encoding)
        ));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn prompt_influence_is_local_and_origin_receipts_round_trip() {
        let influence = IntegrityAtom::PromptSlotInfluence(Box::new(PromptSlotInfluence {
            role: PromptSlotRole::Quote,
            kernel_name: "assistant".into(),
            surface: "chat".into(),
            subject: "ada".into(),
            event_id: None,
            slot_digest: [1; 32],
            value_digest: [2; 32],
            snapshot_digest: None,
            target_path: None,
        }));
        assert!(matches!(
            encode(&mut Writer::payload(), &influence),
            Err(Error::Encoding)
        ));
        for origin in [
            IngestOrigin::UrlFetch {
                url: "http://a.example".into(),
                redirects: vec![],
                anonymous: false,
                final_url: "https://a.example".into(),
            },
            IngestOrigin::Tool {
                skill: "calendar".into(),
                endpoint: "https://a.example".into(),
                audience: "ada".into(),
            },
        ] {
            let stamp = IngestStamp {
                authenticated_origin: Some(origin.clone()),
                received_at: "2026-12-14T14:15:10Z".into(),
                value_digest: [2; 32],
                confidentiality: vec![],
            };
            let label = external_ingest_label(&origin, &stamp).unwrap();
            let mut output = Writer::payload();
            encode(&mut output, &label).unwrap();
            assert_eq!(
                decode::<Label>(&mut Reader::payload(&output.finish())).unwrap(),
                label
            );
        }
    }

    #[test]
    fn a_fetched_pictures_evidence_round_trips_and_a_malformed_flag_is_refused() {
        let record = picture_record(
            "run",
            "http://a.example/go",
            "https://b.example:8443/pic.png",
            "2026-12-20T10:00:00Z",
            "sha256:aa",
            Some("code"),
        )
        .unwrap();
        for code_hash in [Some("code".to_string()), None] {
            let mut evidence = record.evidence.clone();
            evidence[1] = IntegrityAtom::NetworkProvenance {
                host: "b.example:8443".into(),
                tls: true,
                code_hash,
            };
            let label = Label {
                confidentiality: vec![],
                integrity: evidence,
            };
            let mut output = Writer::payload();
            encode(&mut output, &label).unwrap();
            assert_eq!(
                decode::<Label>(&mut Reader::payload(&output.finish())).unwrap(),
                label
            );
        }
        let mut output = Writer::payload();
        IntegrityAtom::NetworkProvenance {
            host: "b.example".into(),
            tls: true,
            code_hash: None,
        }
        .write(&mut output)
        .unwrap();
        let mut bytes = output.finish();
        // The TLS flag is the byte before the absent code hash's marker.
        let flag = bytes.len() - 2;
        assert_eq!(bytes[flag], 1);
        bytes[flag] = 2;
        assert!(matches!(
            IntegrityAtom::read(&mut Reader::payload(&bytes)),
            Err(Error::Encoding)
        ));
    }

    #[test]
    fn preserves_evidence_and_rejects_trailing_bytes() {
        let label = Label {
            confidentiality: vec![
                vec![
                    Atom::User("a😀".into()),
                    Atom::Runtime {
                        environment: RuntimeEnvironment::Server {
                            operator: "operator".into(),
                            image_hash: None,
                            attestation: Some("measurement".into()),
                        },
                    },
                ],
                vec![Atom::Expires(123)],
            ],
            integrity: vec![IntegrityAtom::ExternalIngest(ExternalIngest::Fetch {
                kind: IngestKind::Fetch,
                pinned_source: PinnedSource {
                    url: "https://example.org".into(),
                    commit_sha: "commit".into(),
                },
                received_at: "t".into(),
                value_digest: "digest".into(),
            })],
        };
        let mut output = Writer::payload();
        encode(&mut output, &label).unwrap();
        let mut bytes = output.finish();
        assert_eq!(
            decode::<Label>(&mut Reader::payload(&bytes)).unwrap(),
            label
        );
        bytes.push(0);
        let len = bytes.len() as u32 - 4;
        bytes[..4].copy_from_slice(&len.to_le_bytes());
        assert!(decode::<Label>(&mut Reader::payload(&bytes)).is_err());
    }
}
