//! Proof of a declared guest file on an already published native mount.

use super::*;

#[derive(Debug, PartialEq, Eq)]
pub struct GuestAsset {
    subscription: u32,
    plan: [u8; 32],
    specifier: String,
    hash: [u8; 32],
    size: u32,
}

impl GuestAsset {
    pub fn subscription(&self) -> u32 {
        self.subscription
    }
    pub fn plan(&self) -> [u8; 32] {
        self.plan
    }
    pub fn specifier(&self) -> &str {
        &self.specifier
    }
    pub fn hash(&self) -> [u8; 32] {
        self.hash
    }
    pub fn size(&self) -> u32 {
        self.size
    }
}

impl Core {
    pub fn native_guest_asset(
        &self,
        subscription: u32,
        plan: [u8; 32],
        specifier: &str,
    ) -> Option<GuestAsset> {
        let file = self
            .browser
            .mounted_guest_file(subscription, plan, specifier)?;
        Some(GuestAsset {
            subscription,
            plan,
            specifier: specifier.to_owned(),
            hash: file.hash,
            size: file.size,
        })
    }
}
