//! Portable module policies and their canonical fid1 manifest projection (§4.3.6).

use super::*;
use sha2::{Digest, Sha256};

record! {
    ModulePolicy {
        module: [u8;32],
        symbol: Text,
        rules: Vec<ExchangeRule>,
    }
}

record! {
    ExchangeRule {
        name: Text,
        guard: ExchangeGuard,
    }
}

tagged! {
    ExchangeGuard {
        0 => Reader { variable: Text },
        1 => Transformation { chain: Vec<WitnessStep>, to_seal: bool },
    }
}

tagged! {
    WitnessStep {
        0 => Export { symbol: Text },
        1 => CustodySeal,
    }
}

record! {
    /// An exported implementation in this plan's function table.
    Transformation {
        module: [u8;32],
        symbol: Text,
        binding: [u8;32],
    }
}

impl PolicyAtom {
    pub fn module_reference(&self) -> Option<(&[u8; 32], &Text, &[u8; 32])> {
        if self.kind != atom_kind::MODULE_POLICY
            || !self.guards.is_empty()
            || !self.evidence.is_empty()
        {
            return None;
        }
        match self.parameters.as_slice() {
            [
                AtomParameter::Digest { bytes: module },
                AtomParameter::Text { value },
                AtomParameter::Digest { bytes: digest },
            ] => Some((module, value, digest)),
            _ => None,
        }
    }
}

// The grammar is closed. Keys below appear in canonical UTF-8 order.
struct Manifest(Sha256);

impl Manifest {
    fn bytes(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    fn text(&mut self, s: &str) {
        if s.len() <= 64 {
            self.bytes(&[0x24, s.len() as u8]);
            self.bytes(s.as_bytes());
        } else {
            self.bytes(&[0xf0]);
            self.bytes(&Sha256::digest(s.as_bytes()));
        }
    }

    fn field(&mut self, key: &str, value: &str) {
        self.text(key);
        self.text(value);
    }

    fn version(&mut self, key: &str) {
        self.text(key);
        self.bytes(&[0x23]);
        self.bytes(&1f64.to_be_bytes());
    }

    fn variable(&mut self, key: &str, name: &str) {
        self.text(key);
        self.bytes(&[0x11]);
        self.field("var", name);
        self.bytes(&[0]);
    }

    fn transformed(&mut self, steps: &[WitnessStep]) -> Option<()> {
        let (step, rest) = steps.split_first()?;
        self.bytes(&[0x11]);
        self.text("identity");
        self.bytes(&[0x11]);
        match step {
            WitnessStep::Export { symbol } => {
                self.field("kind", "verified");
                self.text("moduleIdentity");
                self.bytes(&[0x11]);
                self.field("thisPolicyField", "moduleIdentity");
                self.bytes(&[0]);
                self.field("symbol", name(symbol)?);
            }
            WitnessStep::CustodySeal if rest.is_empty() => {
                self.field("builtinId", "cfc-custody-seal");
                self.field("kind", "builtin");
            }
            _ => return None,
        }
        self.bytes(&[0]);
        if !rest.is_empty() {
            self.text("inputWitness");
            self.transformed(rest)?;
        }
        self.field("type", "https://commonfabric.org/cfc/atom/TransformedBy");
        self.bytes(&[0]);
        Some(())
    }

    fn rule(&mut self, rule: &ExchangeRule) -> Option<()> {
        self.bytes(&[0x11]);
        self.field("name", name(&rule.name)?);
        self.text("postCondition");
        self.bytes(&[0x11]);
        self.text("confidentiality");
        self.bytes(&[0x10]);
        match &rule.guard {
            ExchangeGuard::Reader { variable } => {
                self.bytes(&[0x11]);
                self.variable("subject", name(variable)?);
                self.field("type", "https://commonfabric.org/cfc/atom/User");
                self.bytes(&[0]);
            }
            ExchangeGuard::Transformation { to_seal: true, .. } => {
                self.bytes(&[0x11]);
                self.field("name", "cfc-custody-seal");
                self.field("type", "https://commonfabric.org/cfc/atom/Builtin");
                self.bytes(&[0]);
            }
            _ => {}
        }
        self.bytes(&[0]);
        self.text("integrity");
        self.bytes(&[0x10, 0, 0]);
        self.text("preCondition");
        self.bytes(&[0x11]);
        self.text("confidentiality");
        self.bytes(&[0x10, 0x11]);
        self.text("thisPolicy");
        self.bytes(&[0x22, 1, 0, 0]);
        self.text("integrity");
        self.bytes(&[0x10]);
        match &rule.guard {
            ExchangeGuard::Reader { variable } => {
                self.bytes(&[0x11]);
                self.variable("principal", name(variable)?);
                self.field("role", "reader");
                self.text("space");
                self.bytes(&[0x11]);
                self.field("thisPolicyField", "subject");
                self.bytes(&[0]);
                self.field("type", "https://commonfabric.org/cfc/atom/HasRole");
                self.bytes(&[0]);
            }
            ExchangeGuard::Transformation { chain, .. } => {
                if chain.len() > 4 || !matches!(chain.first(), Some(WitnessStep::Export { .. })) {
                    return None;
                }
                self.transformed(chain)?;
            }
        }
        self.bytes(&[0, 0, 0]);
        Some(())
    }
}

fn name(value: &Text) -> Option<&str> {
    std::str::from_utf8(value.index_key())
        .ok()
        .filter(|s| !s.is_empty())
}

impl ModulePolicy {
    /// Hashes the source template independently of installation and the current space.
    pub fn digest(&self) -> Option<[u8; 32]> {
        if self.rules.is_empty() || self.module == [0; 32] {
            return None;
        }
        let mut out = Manifest(Sha256::new());
        out.bytes(&[0x11]);
        out.field("domain", "cfc/policy-manifest/v1");
        out.text("manifest");
        out.bytes(&[0x11]);
        out.version("formatVersion");
        let mut identity = String::from("sha256:");
        for byte in self.module {
            for digit in [byte >> 4, byte & 15] {
                identity.push(b"0123456789abcdef"[digit as usize] as char);
            }
        }
        out.field("moduleIdentity", &identity);
        out.field("symbol", name(&self.symbol)?);
        out.text("template");
        out.bytes(&[0x11]);
        out.text("dependencies");
        out.bytes(&[0x11]);
        out.text("authorityOnly");
        out.bytes(&[0x10, 0]);
        out.text("dataBearing");
        out.bytes(&[0x10, 0, 0]);
        out.text("exchangeRules");
        out.bytes(&[0x10]);
        for rule in &self.rules {
            out.rule(rule)?;
        }
        out.bytes(&[0]);
        out.text("integrityRequirements");
        out.bytes(&[0x11, 0]);
        out.version("templateVersion");
        out.bytes(&[0, 0, 0]);
        Some(out.0.finalize().into())
    }
}

impl ModulePolicy {
    /// Lists the exports that the rules accept as witnesses.
    pub fn exports(&self) -> impl Iterator<Item = &Text> {
        self.rules
            .iter()
            .flat_map(|rule| match &rule.guard {
                ExchangeGuard::Transformation { chain, .. } => chain.as_slice(),
                ExchangeGuard::Reader { .. } => &[],
            })
            .filter_map(|step| match step {
                WitnessStep::Export { symbol } => Some(symbol),
                WitnessStep::CustodySeal => None,
            })
    }

    pub fn mentions(&self, name: &Text) -> bool {
        self.exports().any(|symbol| symbol == name)
    }
}
