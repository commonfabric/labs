//! Typed peer operations carried by the authenticated frame transport.

use super::{
    Peer, Pending, invalid,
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
    RoleCheck(RoleCheck),
}

impl Control {
    pub(super) fn parse(kind: Kind, data: &[u8]) -> Outcome<Self> {
        Ok(match kind {
            Kind::PathUpdate | Kind::PathRelease => {
                let path: PathUpdate = decode(data)?;
                path.validate()?;
                if kind == Kind::PathUpdate {
                    Self::PathUpdate(path)
                } else {
                    Self::PathRelease(path)
                }
            }
            Kind::TopologyUpdate => {
                let (id, t): (Key, Topology) = decode(data)?;
                t.check(&[], [0; 32]).map_err(invalid)?;
                Self::TopologyUpdate(id, t)
            }
            Kind::RuleWatch => Self::RuleWatch(decode(data)?),
            Kind::RuleWake => Self::RuleWake(decode(data)?),
            Kind::RoleCheck => Self::RoleCheck(decode(data)?),
            _ => return Err(Refusal),
        })
    }
}

impl PathUpdate {
    fn validate(&self) -> Outcome<()> {
        Topology::root(super::topology::Origin {
            space: self.target,
            generation: 0,
            position: 0,
        })
        .check(&self.visited_path, self.target)
        .map_err(invalid)
    }
}

impl Peer {
    pub fn path_update(&self, path: &PathUpdate) -> Outcome<Topology> {
        path.validate()?;
        let t: Topology = decode(&self.send(Kind::PathUpdate, encode(path)?)?.wait()?)?;
        t.check(&path.visited_path, path.target).map_err(invalid)?;
        Ok(t)
    }
    pub fn path_release(&self, path: &PathUpdate) -> Outcome<Pending> {
        path.validate()?;
        self.send(Kind::PathRelease, encode(path)?)
    }
    pub fn topology_update(&self, id: Key, t: &Topology) -> Outcome<Pending> {
        self.send(Kind::TopologyUpdate, encode(&(id, t))?)
    }
    pub fn rule_watch(&self, w: &RuleWatch) -> Outcome<RuleWake> {
        decode(&self.send(Kind::RuleWatch, encode(w)?)?.wait()?)
    }
    pub fn rule_wake(&self, w: &RuleWake) -> Outcome<Pending> {
        self.send(Kind::RuleWake, encode(w)?)
    }
    pub fn role_check(&self, q: &RoleCheck) -> Outcome<RoleLease> {
        let l: RoleLease = decode(&self.send(Kind::RoleCheck, encode(q)?)?.wait()?)?;
        l.verify(self, q)?;
        Ok(l)
    }
}
