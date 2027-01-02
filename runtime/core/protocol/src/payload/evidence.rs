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

impl<T: Binary> Binary for Vec<T> {
    fn read(input: &mut Reader) -> Result<Self> {
        list(input, T::read)
    }
    fn write(&self, out: &mut Writer) -> Result<()> {
        count(out, self.len())?;
        self.iter().try_for_each(|v| v.write(out))
    }
}

impl<const N: usize> Binary for [u8; N] {
    fn read(input: &mut Reader) -> Result<Self> {
        input.fixed()
    }
    fn write(&self, out: &mut Writer) -> Result<()> {
        out.bytes(self)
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

impl Binary for Label {
    fn read(input: &mut Reader) -> Result<Self> {
        Ok(Self {
            confidentiality: Binary::read(input)?,
            integrity: Binary::read(input)?,
        })
    }
    /// Leaves out which functions made the value, because only the server that
    /// ran them vouches for them. With less evidence, a receiver can only
    /// refuse more.
    fn write(&self, out: &mut Writer) -> Result<()> {
        self.confidentiality.write(out)?;
        let sent = |atom: &&IntegrityAtom| !matches!(atom, IntegrityAtom::TransformedBy(_));
        count(out, self.integrity.iter().filter(sent).count())?;
        let mut sent = self.integrity.iter().filter(sent);
        sent.try_for_each(|atom| atom.write(out))
    }
}
fields!(PinnedSource { url, commit_sha });
fields!(CommandCapture {
    kernel_name,
    subject,
    surface,
    event_id,
    value_digest
});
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
            7 => Self::Caveat {
                kind: String::read(input)?,
                source: input.fixed()?,
            },
            6 => Self::Redacted {
                digest: input.fixed()?,
            },
            5 => Self::Runtime {
                environment: Binary::read(input)?,
            },
            _ => return Err(Error::Encoding),
        })
    }
    fn write(&self, out: &mut Writer) -> Result<()> {
        match self {
            Self::ModulePolicy(_) | Self::CustodySeal | Self::SpaceReader { .. } => {
                Err(Error::Encoding)
            }
            Self::Caveat { kind, source } => {
                out.byte(7)?;
                kind.write(out)?;
                out.bytes(source)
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
            6 => Self::PromptSlotBound(Box::new(Binary::read(input)?)),
            _ => return Err(Error::Encoding),
        })
    }
    fn write(&self, out: &mut Writer) -> Result<()> {
        match self {
            // RULING-PENDING(LABEL-101) Influence stays inside the trusted harness.
            #[cfg(not(target_arch = "wasm32"))]
            Self::PromptSlotInfluence(_) => Err(Error::Encoding),
            Self::TransformedBy(_) => Err(Error::Encoding),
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
            Self::PromptSlotBound(capture) => {
                out.byte(6)?;
                capture.write(out)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::Operation as Approved;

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
    fn a_label_travels_without_the_functions_that_made_its_value() {
        let sent = Label {
            confidentiality: vec![vec![Atom::User("did:ada".into())]],
            integrity: vec![IntegrityAtom::RuntimeImage {
                image_hash: "image".into(),
            }],
        };
        let operation = Approved::Verified {
            code_hash: [1; 32],
            operation: "tally".into(),
        };
        let mut made =
            decisions::exchange::derive_transformed_label(std::slice::from_ref(&sent), &operation);
        made.integrity.extend(sent.integrity.iter().cloned());
        assert_eq!(made.integrity.len(), 2);
        let mut output = Writer::payload();
        encode(&mut output, &made).unwrap();
        let received = decode::<Label>(&mut Reader::payload(&output.finish()));
        assert_eq!(received.unwrap(), sent);
        // A list of claims that is no label can be a requirement.
        assert!(encode(&mut Writer::payload(), &made.integrity).is_err());
    }

    /// The client's own check of a label reads the same bytes
    /// (`runtime/client/test/protocol.test.ts`).
    #[test]
    fn every_claim_that_may_travel_has_the_bytes_that_the_client_reads() {
        let label = Label {
            confidentiality: vec![
                vec![Atom::User("did:ada".into())],
                vec![Atom::Caveat {
                    kind: commonfabric_core_kernel::PROMPT_RISK.into(),
                    source: [42; 32],
                }],
            ],
            integrity: vec![
                IntegrityAtom::PolicyCertified {
                    policy_id: "approved".into(),
                    enforcer: None,
                },
                IntegrityAtom::AuthoredBy {
                    sender: "did:ada".into(),
                    message_id: None,
                },
                IntegrityAtom::ExternalIngest(ExternalIngest::Channel {
                    channel: "feed".into(),
                    audience: "did:ada".into(),
                    received_at: "t".into(),
                    value_digest: "digest".into(),
                }),
                IntegrityAtom::RuntimeImage {
                    image_hash: "image".into(),
                },
                IntegrityAtom::RepresentsPrincipal {
                    subject: "did:ada".into(),
                },
                IntegrityAtom::AuthoredFor {
                    principal: "did:ada".into(),
                    delegate: "did:agent".into(),
                },
                IntegrityAtom::PromptSlotBound(Box::new(CommandCapture {
                    kernel_name: "commonfabric-server".into(),
                    subject: "did:ada".into(),
                    surface: "bakery".into(),
                    event_id: "e1".into(),
                    value_digest: [2; 32],
                })),
            ],
        };
        let mut output = Writer::payload();
        label.write(&mut output).unwrap();
        let bytes = output.finish();
        let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, include_str!("../../tests/label.hex").trim());
        let read = Label::read(&mut Reader::payload(&bytes));
        assert_eq!(read.unwrap(), label);
    }

    #[test]
    fn preserves_evidence_and_rejects_trailing_bytes() {
        let mut label = Label {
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
                vec![Atom::Caveat {
                    kind: commonfabric_core_kernel::PROMPT_RISK.into(),
                    source: [42; 32],
                }],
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
        label
            .integrity
            .push(IntegrityAtom::PromptSlotBound(Box::new(CommandCapture {
                kernel_name: "commonfabric-server".into(),
                subject: "did:ada".into(),
                surface: "bakery".into(),
                event_id: "e1".into(),
                value_digest: [2; 32],
            })));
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
