//! Accounts image allocations and provides copy-on-write maps and directories.

use std::{
    alloc::Layout,
    borrow::Borrow,
    cmp::Ordering,
    ops::{Deref, DerefMut},
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
};

/// Counts the owned allocations of one space's loaded images, including
/// historical versions. Sizes include buffer capacities and allocation
/// layouts, excluding allocator bookkeeping and temporary work buffers.
#[derive(Clone, Default)]
pub struct MemoryAccounting(Arc<Arena>);

#[derive(Default)]
struct Arena {
    bytes: AtomicUsize,
    tick: AtomicU64,
    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    budget: Option<usize>,
    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    blobs: std::sync::Mutex<std::sync::Weak<super::blobs::Blobs>>,
    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    batch: AtomicU64,
}

impl MemoryAccounting {
    /// Bytes still owned by any image in this space.
    pub fn total_bytes(&self) -> usize {
        self.0.bytes.load(Relaxed)
    }

    /// Checks a prospective allocation including roots pinned by readers.
    pub(super) fn check_room(&self, extra: usize) -> super::Result<()> {
        #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
        if let Some(limit) = self.0.budget {
            let available = Self::usable(limit);
            return self.with_eviction(extra, || {
                if self.total_bytes().saturating_add(extra) > available {
                    Err(super::Error::BUDGET_EXCEEDED)
                } else {
                    Ok(())
                }
            });
        }
        let _ = extra;
        Ok(())
    }

    pub(super) fn tick(&self) -> u64 {
        self.0.tick.load(Relaxed)
    }

    pub(super) fn advance_tick(&self, tick: u64) {
        self.0.tick.fetch_max(tick, Relaxed);
    }

    pub(super) fn same_space(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(super) fn allocate<T>(&self, value: T, buffers: usize) -> Arc<Allocation<T>> {
        Arc::new(Allocation::new(self.clone(), value, buffers))
    }
}

/// Ties each allocation and its owned buffers to the lifetime of its data.
pub struct Allocation<T> {
    data: T,
    pub(super) accounting: MemoryAccounting,
    buffers: usize,
}

impl<T> Allocation<T> {
    fn new(accounting: MemoryAccounting, value: T, buffers: usize) -> Self {
        accounting
            .0
            .bytes
            .fetch_add(Self::arc_bytes() + buffers, Relaxed);
        Self {
            data: value,
            accounting,
            buffers,
        }
    }

    fn arc_bytes() -> usize {
        arc_bytes::<Self>()
    }

    pub(super) fn bytes(&self) -> usize {
        Self::arc_bytes() + self.buffers
    }

    pub(super) fn resize(&mut self, buffers: usize) -> super::Result<()> {
        if buffers > self.buffers {
            #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
            self.accounting.claim_required(buffers - self.buffers)?;
            #[cfg(not(all(feature = "server", not(target_arch = "wasm32"))))]
            self.accounting
                .0
                .bytes
                .fetch_add(buffers - self.buffers, Relaxed);
        } else if buffers < self.buffers {
            self.accounting
                .0
                .bytes
                .fetch_sub(self.buffers - buffers, Relaxed);
        }
        self.buffers = buffers;
        Ok(())
    }
}

impl<T: Clone> Clone for Allocation<T> {
    fn clone(&self) -> Self {
        Self::new(self.accounting.clone(), self.data.clone(), self.buffers)
    }
}

impl<T> Drop for Allocation<T> {
    fn drop(&mut self) {
        self.accounting.0.bytes.fetch_sub(self.bytes(), Relaxed);
    }
}

impl<T> Deref for Allocation<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.data
    }
}

impl<T> DerefMut for Allocation<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.data
    }
}

commonfabric_core_oplib::select_build! {
    browser {
        // Directory and tree nodes have no weak observers. Reuse their
        // allocation path for a shared edit, including the arena charge.
        fn edit_allocation<T: Clone>(node: &mut Arc<Allocation<T>>) -> &mut Allocation<T> {
            if Arc::get_mut(node).is_none() {
                *node = node.accounting.allocate(node.data.clone(), node.buffers);
            }
            Arc::get_mut(node).expect("Private image node")
        }
    }
    full {
        fn edit_allocation<T: Clone>(node: &mut Arc<Allocation<T>>) -> &mut Allocation<T> {
            Arc::make_mut(node)
        }
    }
}

const FANOUT: usize = 16;

/// The typed allocation at the end of a directory path.
pub(super) trait Chunk: Sized {
    type Handle: Clone;
    fn wrap(leaf: Arc<Allocation<Self>>) -> Self::Handle;
    fn get_leaf(handle: &Self::Handle) -> &Arc<Allocation<Self>>;
    fn edit_leaf(handle: &mut Self::Handle) -> &mut Arc<Allocation<Self>>;
}

#[cfg(not(target_arch = "wasm32"))]
impl<T> Chunk for T {
    type Handle = Arc<Allocation<T>>;
    fn wrap(leaf: Self::Handle) -> Self::Handle {
        leaf
    }
    fn get_leaf(handle: &Self::Handle) -> &Self::Handle {
        handle
    }
    fn edit_leaf(handle: &mut Self::Handle) -> &mut Self::Handle {
        handle
    }
}

#[derive(Clone)]
enum DirectoryNode<L> {
    Branch(Arc<Allocation<[Option<Self>; FANOUT]>>),
    Leaf(L),
}

/// Sparse direct indexing with a bounded number of array reads and path copies.
/// A single chunk needs no branches. Each added level covers four more
/// bits of the index, up to eight levels for a full-width field ID.
pub(super) struct Directory<T: Chunk> {
    root: Option<DirectoryNode<T::Handle>>,
    levels: usize,
}

impl<T: Chunk> Default for Directory<T> {
    fn default() -> Self {
        Self {
            root: None,
            levels: 0,
        }
    }
}

impl<T: Chunk> Clone for Directory<T> {
    fn clone(&self) -> Self {
        Self {
            root: self.root.clone(),
            levels: self.levels,
        }
    }
}

fn levels(index: u32) -> usize {
    (u32::BITS - index.leading_zeros()).div_ceil(4) as usize
}

impl<T: Chunk> Directory<T> {
    pub(super) fn get(&self, index: u32) -> Option<&Arc<Allocation<T>>> {
        leaf(&self.root, self.levels, index).map(T::get_leaf)
    }

    pub(super) fn edit(
        &mut self,
        index: u32,
        accounting: &MemoryAccounting,
        create: impl FnOnce() -> (T, usize),
    ) -> &mut Allocation<T>
    where
        T: Clone,
    {
        let node = leaf_slot(&mut self.root, &mut self.levels, index, accounting);
        let DirectoryNode::Leaf(leaf) = node.get_or_insert_with(|| {
            let (value, buffers) = create();
            DirectoryNode::Leaf(T::wrap(accounting.allocate(value, buffers)))
        }) else {
            unreachable!("Directory depth matches the root")
        };
        edit_allocation(T::edit_leaf(leaf))
    }

    pub(super) fn bytes(&self, children: impl Fn(&T) -> usize) -> usize {
        fn walk<T: Chunk>(
            node: &DirectoryNode<T::Handle>,
            children: &impl Fn(&T) -> usize,
        ) -> usize {
            match node {
                DirectoryNode::Leaf(leaf) => {
                    let leaf = T::get_leaf(leaf);
                    leaf.bytes() + children(leaf)
                }
                DirectoryNode::Branch(branch) => {
                    branch.bytes()
                        + branch
                            .iter()
                            .flatten()
                            .map(|child| walk::<T>(child, children))
                            .sum::<usize>()
                }
            }
        }

        self.root
            .as_ref()
            .map_or(0, |node| walk::<T>(node, &children))
    }
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn leaf<L>(root: &Option<DirectoryNode<L>>, levels_count: usize, index: u32) -> Option<&L> {
    if levels(index) > levels_count {
        return None;
    }
    let mut node = root.as_ref()?;
    for level in (0..levels_count).rev() {
        let DirectoryNode::Branch(branch) = node else {
            unreachable!("Directory depth matches the root")
        };
        node = branch[digit(index, level)].as_ref()?;
    }
    let DirectoryNode::Leaf(leaf) = node else {
        unreachable!("Directory depth matches the root")
    };
    Some(leaf)
}

/// Copies just the path to the requested slot, independently of the column type.
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn leaf_slot<'a, L: Clone>(
    root: &'a mut Option<DirectoryNode<L>>,
    height: &mut usize,
    index: u32,
    accounting: &MemoryAccounting,
) -> &'a mut Option<DirectoryNode<L>> {
    let required = levels(index);
    while *height < required {
        if let Some(previous) = root.take() {
            let mut children = std::array::from_fn(|_| None);
            children[0] = Some(previous);
            *root = Some(DirectoryNode::Branch(accounting.allocate(children, 0)));
        }
        *height += 1;
    }
    let mut node = root;
    for level in (0..*height).rev() {
        let branch = node.get_or_insert_with(|| {
            DirectoryNode::Branch(accounting.allocate(std::array::from_fn(|_| None), 0))
        });
        let DirectoryNode::Branch(branch) = branch else {
            unreachable!("Directory depth matches the root")
        };
        node = &mut edit_allocation(branch)[digit(index, level)];
    }
    node
}

fn digit(index: u32, level: usize) -> usize {
    ((index >> (level * 4)) & 15) as usize
}

type Link<K, V> = Option<Arc<Allocation<Node<K, V>>>>;

#[derive(Clone)]
struct Node<K, V> {
    key: K,
    value: V,
    left: Link<K, V>,
    right: Link<K, V>,
    height: u8,
}

/// An AVL tree. Each edit copies only the search path and any rotation nodes.
pub(super) struct Map<K, V>(Link<K, V>);

impl<K, V> Default for Map<K, V> {
    fn default() -> Self {
        Self(None)
    }
}

impl<K, V> Clone for Map<K, V> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<K, V> Map<K, V> {
    /// Builds a balanced tree in one pass over strictly increasing keys.
    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub(super) fn from_sorted(arena: &MemoryAccounting, entries: &[(K, V)]) -> super::Result<Self>
    where
        K: Copy,
        V: Copy,
    {
        if entries.is_empty() {
            return Ok(Self::default());
        }
        let mid = entries.len() / 2;
        let (key, value) = entries[mid];
        let left = Self::from_sorted(arena, &entries[..mid])?.0;
        let right = Self::from_sorted(arena, &entries[mid + 1..])?.0;
        let height = 1 + height(&left).max(height(&right));
        arena.claim_required(Self::node_bytes())?;
        Ok(Self(Some(Arc::new(Allocation {
            data: Node {
                key,
                value,
                left,
                right,
                height,
            },
            accounting: arena.clone(),
            buffers: 0,
        }))))
    }

    pub(super) fn shares_root(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(left), Some(right)) => Arc::ptr_eq(left, right),
            (None, None) => true,
            _ => false,
        }
    }

    #[cfg(feature = "server")]
    pub(super) fn first(&self) -> Option<(&K, &V)> {
        let mut node = self.0.as_deref()?;
        while let Some(left) = node.left.as_deref() {
            node = left;
        }
        Some((&node.key, &node.value))
    }

    pub(super) fn node_bytes() -> usize {
        Allocation::<Node<K, V>>::arc_bytes()
    }

    pub(super) fn get<Q: Ord + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        let mut link = &self.0;
        while let Some(node) = link {
            match key.cmp(node.key.borrow()) {
                Ordering::Less => link = &node.left,
                Ordering::Greater => link = &node.right,
                Ordering::Equal => return Some(&node.value),
            }
        }
        None
    }

    pub(super) fn iter(&self) -> Entries<'_, K, V>
    where
        K: Ord,
    {
        self.entries::<K>(None)
    }

    pub(super) fn range_from<Q: Ord + ?Sized>(&self, low: &Q) -> Entries<'_, K, V>
    where
        K: Borrow<Q> + Ord,
    {
        self.entries(Some(low))
    }

    fn entries<Q>(&self, low: Option<&Q>) -> Entries<'_, K, V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        let mut stack = Vec::new();
        let mut link = &self.0;
        while let Some(node) = link {
            if low.is_some_and(|low| node.key.borrow() < low) {
                link = &node.right;
            } else {
                stack.push(&***node);
                link = &node.left;
            }
        }
        Entries(stack)
    }
}

/// Iterates an image index in ascending key order.
pub struct Entries<'a, K, V>(Vec<&'a Node<K, V>>);

impl<'a, K, V> Iterator for Entries<'a, K, V> {
    type Item = (&'a K, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        let node = self.0.pop()?;
        let mut link = &node.right;
        while let Some(node) = link {
            self.0.push(&***node);
            link = &node.left;
        }
        Some((&node.key, &node.value))
    }
}

impl<K: Ord + Clone, V: Clone> Map<K, V> {
    pub(super) fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        let mut link = &mut self.0;
        while let Some(node) = link {
            let node = edit_allocation(node);
            match key.cmp(&node.key) {
                Ordering::Less => link = &mut node.left,
                Ordering::Greater => link = &mut node.right,
                Ordering::Equal => return Some(&mut node.value),
            }
        }
        None
    }

    pub(super) fn insert(&mut self, accounting: &MemoryAccounting, key: K, value: V) {
        insert(&mut self.0, accounting, key, value);
    }

    #[cfg(feature = "server")]
    pub(super) fn pop_first(&mut self) -> Option<(K, V)> {
        self.0.as_ref()?;
        Some(remove_first(&mut self.0))
    }

    pub(super) fn remove<Q: Ord + ?Sized>(&mut self, key: &Q)
    where
        K: Borrow<Q>,
    {
        remove(&mut self.0, key);
    }
}

fn insert<K: Ord + Clone, V: Clone>(
    link: &mut Link<K, V>,
    accounting: &MemoryAccounting,
    key: K,
    value: V,
) {
    let Some(node) = link else {
        *link = Some(accounting.allocate(
            Node {
                key,
                value,
                left: None,
                right: None,
                height: 1,
            },
            0,
        ));
        return;
    };
    let node = edit_allocation(node);
    match key.cmp(&node.key) {
        Ordering::Less => insert(&mut node.left, accounting, key, value),
        Ordering::Greater => insert(&mut node.right, accounting, key, value),
        Ordering::Equal => {
            node.value = value;
            return;
        }
    }
    balance(link);
}

fn remove<K, V, Q>(link: &mut Link<K, V>, key: &Q)
where
    K: Ord + Clone + Borrow<Q>,
    V: Clone,
    Q: Ord + ?Sized,
{
    let Some(node) = link else {
        return;
    };
    let node = edit_allocation(node);
    match key.cmp(node.key.borrow()) {
        Ordering::Less => remove(&mut node.left, key),
        Ordering::Greater => remove(&mut node.right, key),
        Ordering::Equal => {
            if node.left.is_none() {
                *link = node.right.take();
                return;
            }
            if node.right.is_none() {
                *link = node.left.take();
                return;
            }
            let (key, value) = remove_first(&mut node.right);
            node.key = key;
            node.value = value;
        }
    }
    balance(link);
}

fn remove_first<K: Clone, V: Clone>(link: &mut Link<K, V>) -> (K, V) {
    let node = edit_allocation(link.as_mut().expect("Subtree is nonempty"));
    if node.left.is_none() {
        let result = (node.key.clone(), node.value.clone());
        *link = node.right.take();
        return result;
    }
    let result = remove_first(&mut node.left);
    balance(link);
    result
}

fn height<K, V>(link: &Link<K, V>) -> u8 {
    link.as_ref().map_or(0, |node| node.height)
}

fn balance<K: Clone, V: Clone>(link: &mut Link<K, V>) {
    let node = edit_allocation(link.as_mut().expect("Subtree is nonempty"));
    let left = height(&node.left);
    let right = height(&node.right);
    node.height = 1 + left.max(right);
    if left > right + 1 {
        let child = node.left.as_ref().expect("Left subtree is heavier");
        if height(&child.right) > height(&child.left) {
            rotate(&mut node.left, false);
        }
        rotate(link, true);
    } else if right > left + 1 {
        let child = node.right.as_ref().expect("Right subtree is heavier");
        if height(&child.left) > height(&child.right) {
            rotate(&mut node.right, true);
        }
        rotate(link, false);
    }
}

fn rotate<K: Clone, V: Clone>(link: &mut Link<K, V>, right: bool) {
    let mut lower = link.take().expect("Subtree is nonempty");
    let node = edit_allocation(&mut lower);
    let mut upper = if right {
        &mut node.left
    } else {
        &mut node.right
    }
    .take()
    .expect("Rotation has a pivot");
    let pivot = edit_allocation(&mut upper);
    if right {
        node.left = pivot.right.take();
    } else {
        node.right = pivot.left.take();
    }
    node.height = 1 + height(&node.left).max(height(&node.right));
    if right {
        pivot.right = Some(lower);
    } else {
        pivot.left = Some(lower);
    }
    pivot.height = 1 + height(&pivot.left).max(height(&pivot.right));
    *link = Some(upper);
}

/// Sizes the Arc header and payload together, including their alignment.
pub(super) fn arc_bytes<T>() -> usize {
    const {
        let Ok((layout, _)) = Layout::new::<[usize; 2]>().extend(Layout::new::<T>()) else {
            panic!("Arc layout exceeds the address space")
        };
        layout.pad_to_align().size()
    }
}

/// An arena charge for a public Arc payload with a fixed allocation layout.
pub(super) struct Charge {
    arena: MemoryAccounting,
    bytes: usize,
}

impl Charge {
    pub(super) fn new(accounting: &MemoryAccounting, bytes: usize) -> Self {
        accounting.0.bytes.fetch_add(bytes, Relaxed);
        Self {
            arena: accounting.clone(),
            bytes,
        }
    }
}

impl Clone for Charge {
    fn clone(&self) -> Self {
        Self::new(&self.arena, self.bytes)
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.arena.0.bytes.fetch_sub(self.bytes, Relaxed);
    }
}

/// Maps external row keys to positions in a caller-owned array. Snapshots
/// share the same persistent tree as the relation's row identifier index.
#[derive(Clone)]
pub struct SlotIndex<K> {
    arena: MemoryAccounting,
    slots: Map<K, usize>,
}

impl<K> Default for SlotIndex<K> {
    fn default() -> Self {
        Self {
            arena: MemoryAccounting::default(),
            slots: Map::default(),
        }
    }
}

impl<K: Clone + Ord> SlotIndex<K> {
    /// Returns the current slot for a key.
    pub fn get(&self, key: &K) -> Option<usize> {
        self.slots.get(key).copied()
    }

    /// Assigns a slot, replacing any previous mapping.
    pub fn insert(&mut self, key: K, slot: usize) {
        self.slots.insert(&self.arena, key, slot);
    }

    /// Forgets the mapping if it exists.
    pub fn remove(&mut self, key: &K) {
        self.slots.remove(key);
    }

    /// Visits all live mappings in key order.
    pub fn iter(&self) -> Entries<'_, K, usize> {
        self.slots.iter()
    }

    /// Visits mappings starting at the first key at or above the bound.
    pub fn range_from(&self, key: &K) -> Entries<'_, K, usize> {
        self.slots.range_from(key)
    }
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
impl MemoryAccounting {
    // Leave space for a publication and snapshot registrations.
    pub(super) fn usable(limit: usize) -> usize {
        limit - (limit / 16).min(4096)
    }

    /// A concurrent scan can fill the cache between a capacity check and the
    /// actual allocation. Retry the atomic operation before releasing the cache.
    fn with_eviction(
        &self,
        bytes: usize,
        attempt: impl Fn() -> super::Result<()>,
    ) -> super::Result<()> {
        if attempt().is_ok() {
            return Ok(());
        }
        if let Some(blobs) = self.blobs() {
            let target = Self::usable(self.budget_bytes()).saturating_sub(bytes);
            return blobs.trim_and_retry(self, target, attempt);
        }
        attempt()
    }

    fn claim_required(&self, bytes: usize) -> super::Result<()> {
        self.with_eviction(bytes, || self.try_claim(bytes))
    }

    /// Claims capacity atomically so concurrent scans and cache misses
    /// cannot spend the same remaining bytes on their buffers.
    fn try_claim(&self, bytes: usize) -> super::Result<()> {
        let limit = Self::usable(self.budget_bytes());
        self.0
            .bytes
            .try_update(Relaxed, Relaxed, |total| {
                total.checked_add(bytes).filter(|&sum| sum <= limit)
            })
            .map(|_| ())
            .map_err(|_| super::Error::BUDGET_EXCEEDED)
    }

    /// Cache admission already holds the cache lock and must never evict here.
    pub(super) fn try_charge(&self, bytes: usize) -> super::Result<Charge> {
        self.try_claim(bytes)?;
        Ok(Charge {
            arena: self.clone(),
            bytes,
        })
    }

    pub(super) fn bounded(budget: usize) -> Self {
        Self(Arc::new(Arena {
            budget: Some(budget),
            ..Default::default()
        }))
    }

    /// Returns the configured image limit, in bytes.
    pub fn budget_bytes(&self) -> usize {
        self.0.budget.unwrap_or(usize::MAX)
    }

    pub(super) fn published(&self, batch: u64) {
        self.0.batch.store(batch, Relaxed);
    }

    pub(super) fn batch(&self) -> u64 {
        self.0.batch.load(Relaxed)
    }

    /// Returns cached payload bytes. The arena also counts the fixed entry directory.
    pub fn blob_cache_bytes(&self) -> usize {
        self.blobs().map_or(0, |blobs| blobs.bytes())
    }

    /// Releases the read-only WAL mapping before a lease becomes writable.
    pub(crate) fn close_blob_reader(&self) {
        if let Some(blobs) = self.blobs() {
            blobs.close_reader();
        }
    }

    fn blobs(&self) -> Option<Arc<super::blobs::Blobs>> {
        self.0.blobs.lock().expect("Blob source").upgrade()
    }

    /// Relations own the cache so an external meter cannot keep it alive.
    pub(super) fn blob_source(
        &self,
        path: &str,
        db: &crate::binding::Database,
    ) -> super::Result<Arc<super::blobs::Blobs>> {
        let mut weak = self.0.blobs.lock().expect("Blob source");
        if let Some(source) = weak.upgrade() {
            if source.path != path {
                return Err(super::Error::Format("Image belongs to another database"));
            }
            return Ok(source);
        }
        let source = Arc::new(super::blobs::Blobs::new(path, self, db));
        *weak = Arc::downgrade(&source);
        Ok(source)
    }
}
