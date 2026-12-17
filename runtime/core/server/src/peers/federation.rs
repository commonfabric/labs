//! Typed peer operations carried by the authenticated frame transport.

use super::{
    Peer, PeerResult, Pending, invalid,
    membership::{RoleCheck, RoleLease},
    topology::{PathUpdate, Topology},
    watch::{RuleWake, RuleWatch},
    wire::Kind,
};
use commonfabric_core_exec::remote::{Failure::Refusal, Key, Outcome};
use serde::{Serialize, de::DeserializeOwned};

pub(super) fn encode<T: Serialize>(value: &T) -> Outcome<Vec<u8>> {
    rmp_serde::to_vec(value).map_err(invalid)
}

pub(super) fn decode<T: DeserializeOwned + Serialize>(bytes: &[u8]) -> Outcome<T> {
    let value = rmp_serde::from_slice(bytes).map_err(invalid)?;
    if encode(&value)? != bytes {
        return Err(Refusal);
    }
    Ok(value)
}

pub enum Control {
    PathUpdate(PathUpdate),
    PathRelease(PathUpdate),
    TopologyUpdate(Key, Topology),
    RuleWatch(RuleWatch),
    RuleWake(RuleWake),
    RuleEndAck(RuleWatch),
    RoleCheck(RoleCheck),
}

impl Control {
    pub(super) fn parse(kind: Kind, data: &[u8]) -> Outcome<Self> {
        Ok(match kind {
            Kind::PathUpdate | Kind::PathRelease => {
                let path: PathUpdate = decode(data)?;
                if kind == Kind::PathUpdate {
                    Self::PathUpdate(path)
                } else {
                    Self::PathRelease(path)
                }
            }
            Kind::TopologyUpdate => {
                let (id, t): (Key, Topology) = decode(data)?;
                Self::TopologyUpdate(id, t)
            }
            Kind::RuleWatch => Self::RuleWatch(decode(data)?),
            Kind::RuleEndAck => Self::RuleEndAck(decode(data)?),
            Kind::RuleWake => Self::RuleWake(decode(data)?),
            Kind::RoleCheck => Self::RoleCheck(decode(data)?),
            _ => return Err(Refusal),
        })
    }
}

impl PathUpdate {
    pub(super) fn validate(&self) -> PeerResult<()> {
        Topology::root(super::topology::Origin {
            space: self.target,
            generation: 0,
            position: 0,
        })
        .check(&self.visited_path, self.target)
        .map_err(Into::into)
    }
}

impl Peer {
    pub fn path_update(&self, path: &PathUpdate) -> PeerResult<Topology> {
        path.validate()?;
        let t: Topology = decode(&self.send(Kind::PathUpdate, encode(path)?)?.wait_peer()?)?;
        t.check(&path.visited_path, path.target)?;
        Ok(t)
    }
    pub fn path_release(&self, path: &PathUpdate) -> PeerResult<Pending> {
        path.validate()?;
        Ok(self.send(Kind::PathRelease, encode(path)?)?)
    }
    pub fn topology_update(&self, id: Key, t: &Topology) -> Outcome<Pending> {
        self.send(Kind::TopologyUpdate, encode(&(id, t))?)
    }
    pub fn rule_watch(&self, w: &RuleWatch) -> Outcome<RuleWake> {
        decode(&self.send(Kind::RuleWatch, encode(w)?)?.wait()?)
    }
    pub(crate) fn confirm_revocation(&self, w: &RuleWatch) -> crate::HostResult<()> {
        self.send(Kind::RuleEndAck, encode(w).map_err(|_| "Invalid rule end")?)
            .and_then(|pending| pending.wait())
            .map_err(|_| "Rule end acknowledgment failed")?;
        Ok(())
    }

    pub(crate) fn rule_wake(&self, w: &RuleWake) -> Outcome<RuleWatch> {
        decode(&self.send(Kind::RuleWake, encode(w)?)?.wait()?)
    }
    pub fn role_check(&self, q: &RoleCheck) -> Outcome<RoleLease> {
        let l: RoleLease = decode(&self.send(Kind::RoleCheck, encode(q)?)?.wait()?)?;
        l.verify(self, q)?;
        Ok(l)
    }
}
