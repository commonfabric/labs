cargo test --locked -p commonfabric-core-server --lib position
cargo test --locked -p commonfabric-core-server --test space_admin_wire list_positions
echo WITHOUT the comparison
python3 - <<'P'
p='server/src/directory/application/mod.rs'; s=open(p).read()
for a,b in [('if state.last_batch() != self.positions_at {','if false {'),('(last == self.positions_at).then_some(position)','{ let _ = last; Some(position) }')]:
    assert s.count(a)==1,a; s=s.replace(a,b)
open(p,'w').write(s)
P
cargo test --locked -p commonfabric-core-server --lib a_kept_position_is_used || true
echo EPOCH as on main
git checkout -q server/src/directory/application/mod.rs
python3 - <<'P'
p='server/src/directory/application/mod.rs'; s=open(p).read()
a='(last == self.positions_at).then_some(position)'
s=s.replace(a,'{ let _ = last; self.state.as_ref()?.holds(store).ok()?.then_some(position) }')
open(p,'w').write(s)
P
cargo test --locked -p commonfabric-core-server --lib a_kept_position_is_used || true
