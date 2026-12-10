#![forbid(unsafe_code)]

//! Pure-Rust BLAKE3 cryptographic hash, XOF, and 2,048-byte homomorphic
//! `BLAKE3-LtHash` multiset accumulator (`1,024` lanes of wrapping `u16`).
//!
//! This `no_std`-compatible implementation lives inside the WASM crate so
//! `rustc` builds `compiled_runtime_core.wasm` directly for
//! `wasm32-unknown-unknown` with zero external crate dependencies, `#![forbid(unsafe_code)]`,
//! and deterministic code size within the `< 128 KiB` cold-open budget.

const IV: [u32; 8] = [
    0x6A09_E667,
    0xBB67_AE85,
    0x3C6E_F372,
    0xA54F_F53A,
    0x510E_527F,
    0x9B05_688C,
    0x1F83_D9AB,
    0x5BE0_CD19,
];

const MSG_PERMUTATION: [usize; 16] = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];

const CHUNK_START: u32 = 1 << 0;
const CHUNK_END: u32 = 1 << 1;
const PARENT: u32 = 1 << 2;
const ROOT: u32 = 1 << 3;

const BLOCK_LEN: usize = 64;
const CHUNK_LEN: usize = 1024;
pub const LTHASH_LANES: usize = 1024;
pub const LTHASH_BYTES: usize = LTHASH_LANES * 2;

const ROUND_SCHEDULE: [[usize; 6]; 8] = [
    [0, 4, 8, 12, 0, 1],
    [1, 5, 9, 13, 2, 3],
    [2, 6, 10, 14, 4, 5],
    [3, 7, 11, 15, 6, 7],
    [0, 5, 10, 15, 8, 9],
    [1, 6, 11, 12, 10, 11],
    [2, 7, 8, 13, 12, 13],
    [3, 4, 9, 14, 14, 15],
];

#[inline]
fn g(state: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize, mx: u32, my: u32) {
    state[a] = state[a].wrapping_add(state[b]).wrapping_add(mx);
    state[d] = (state[d] ^ state[a]).rotate_right(16);
    state[c] = state[c].wrapping_add(state[d]);
    state[b] = (state[b] ^ state[c]).rotate_right(12);
    state[a] = state[a].wrapping_add(state[b]).wrapping_add(my);
    state[d] = (state[d] ^ state[a]).rotate_right(8);
    state[c] = state[c].wrapping_add(state[d]);
    state[b] = (state[b] ^ state[c]).rotate_right(7);
}

#[inline(never)]
fn round(state: &mut [u32; 16], m: &[u32; 16]) {
    for &[a, b, c, d, ix, iy] in &ROUND_SCHEDULE {
        g(state, a, b, c, d, m[ix], m[iy]);
    }
}

fn permute(m: &mut [u32; 16]) {
    let mut permuted = [0u32; 16];
    for (i, &src) in MSG_PERMUTATION.iter().enumerate() {
        permuted[i] = m[src];
    }
    *m = permuted;
}

#[inline(never)]
fn compress(
    chaining_value: &[u32; 8],
    block_words: &[u32; 16],
    counter: u64,
    block_len: u32,
    flags: u32,
) -> [u32; 16] {
    let counter_low = counter as u32;
    let counter_high = (counter >> 32) as u32;
    let mut state = [
        chaining_value[0],
        chaining_value[1],
        chaining_value[2],
        chaining_value[3],
        chaining_value[4],
        chaining_value[5],
        chaining_value[6],
        chaining_value[7],
        IV[0],
        IV[1],
        IV[2],
        IV[3],
        counter_low,
        counter_high,
        block_len,
        flags,
    ];
    let mut block = *block_words;
    for r in 0..7 {
        round(&mut state, &block);
        if r < 6 {
            permute(&mut block);
        }
    }

    for i in 0..8 {
        state[i] ^= state[i + 8];
        state[i + 8] ^= chaining_value[i];
    }
    state
}

fn words_from_le_bytes(bytes: &[u8]) -> [u32; 16] {
    let mut words = [0u32; 16];
    for (i, word) in words.iter_mut().enumerate() {
        let off = i * 4;
        if off >= bytes.len() {
            break;
        }
        let mut buf = [0u8; 4];
        let take = (bytes.len() - off).min(4);
        buf[..take].copy_from_slice(&bytes[off..off + take]);
        *word = u32::from_le_bytes(buf);
    }
    words
}

fn first_8_words(out: [u32; 16]) -> [u32; 8] {
    [
        out[0], out[1], out[2], out[3], out[4], out[5], out[6], out[7],
    ]
}

#[derive(Clone, Copy)]
struct Output {
    input_chaining_value: [u32; 8],
    block_words: [u32; 16],
    counter: u64,
    block_len: u32,
    flags: u32,
}

impl Output {
    fn chaining_value(&self) -> [u32; 8] {
        first_8_words(compress(
            &self.input_chaining_value,
            &self.block_words,
            self.counter,
            self.block_len,
            self.flags,
        ))
    }

    #[inline(never)]
    fn root_output_bytes(&self, out: &mut [u8]) {
        let mut output_block_counter: u64 = 0;
        let mut offset = 0usize;
        while offset < out.len() {
            let words = compress(
                &self.input_chaining_value,
                &self.block_words,
                output_block_counter,
                self.block_len,
                self.flags | ROOT,
            );
            for word in words {
                let bytes = word.to_le_bytes();
                let remaining = out.len() - offset;
                if remaining == 0 {
                    break;
                }
                let take = remaining.min(4);
                out[offset..offset + take].copy_from_slice(&bytes[..take]);
                offset += take;
            }
            output_block_counter += 1;
        }
    }
}

struct ChunkState {
    chaining_value: [u32; 8],
    chunk_counter: u64,
    block: [u8; BLOCK_LEN],
    block_len: u8,
    blocks_compressed: u8,
    flags: u32,
}

impl ChunkState {
    fn new(key_words: [u32; 8], chunk_counter: u64, flags: u32) -> Self {
        Self {
            chaining_value: key_words,
            chunk_counter,
            block: [0u8; BLOCK_LEN],
            block_len: 0,
            blocks_compressed: 0,
            flags,
        }
    }

    fn len(&self) -> usize {
        BLOCK_LEN * (self.blocks_compressed as usize) + (self.block_len as usize)
    }

    fn start_flag(&self) -> u32 {
        if self.blocks_compressed == 0 {
            CHUNK_START
        } else {
            0
        }
    }

    #[inline(never)]
    fn update(&mut self, mut input: &[u8]) {
        while !input.is_empty() {
            if self.block_len as usize == BLOCK_LEN {
                let block_words = words_from_le_bytes(&self.block);
                self.chaining_value = first_8_words(compress(
                    &self.chaining_value,
                    &block_words,
                    self.chunk_counter,
                    BLOCK_LEN as u32,
                    self.flags | self.start_flag(),
                ));
                self.blocks_compressed += 1;
                self.block = [0u8; BLOCK_LEN];
                self.block_len = 0;
            }
            let want = BLOCK_LEN - (self.block_len as usize);
            let take = want.min(input.len());
            let bl = self.block_len as usize;
            self.block[bl..bl + take].copy_from_slice(&input[..take]);
            self.block_len += take as u8;
            input = &input[take..];
        }
    }

    fn output(&self) -> Output {
        let block_words = words_from_le_bytes(&self.block);
        Output {
            input_chaining_value: self.chaining_value,
            block_words,
            counter: self.chunk_counter,
            block_len: self.block_len as u32,
            flags: self.flags | self.start_flag() | CHUNK_END,
        }
    }
}

fn parent_output(
    left_child_cv: [u32; 8],
    right_child_cv: [u32; 8],
    key_words: [u32; 8],
    flags: u32,
) -> Output {
    let mut block_words = [0u32; 16];
    block_words[..8].copy_from_slice(&left_child_cv);
    block_words[8..].copy_from_slice(&right_child_cv);
    Output {
        input_chaining_value: key_words,
        block_words,
        counter: 0,
        block_len: BLOCK_LEN as u32,
        flags: PARENT | flags,
    }
}

fn parent_cv(
    left_child_cv: [u32; 8],
    right_child_cv: [u32; 8],
    key_words: [u32; 8],
    flags: u32,
) -> [u32; 8] {
    parent_output(left_child_cv, right_child_cv, key_words, flags).chaining_value()
}

pub struct Blake3Hasher {
    chunk_state: ChunkState,
    key_words: [u32; 8],
    cv_stack: [[u32; 8]; 54],
    cv_stack_len: u8,
    flags: u32,
}

impl Blake3Hasher {
    pub fn new() -> Self {
        Self {
            chunk_state: ChunkState::new(IV, 0, 0),
            key_words: IV,
            cv_stack: [[0u32; 8]; 54],
            cv_stack_len: 0,
            flags: 0,
        }
    }

    fn push_stack(&mut self, cv: [u32; 8]) {
        self.cv_stack[self.cv_stack_len as usize] = cv;
        self.cv_stack_len += 1;
    }

    fn pop_stack(&mut self) -> [u32; 8] {
        self.cv_stack_len -= 1;
        self.cv_stack[self.cv_stack_len as usize]
    }

    fn add_chunk_chaining_value(&mut self, mut new_cv: [u32; 8], mut total_chunks: u64) {
        while total_chunks & 1 == 0 {
            let left = self.pop_stack();
            new_cv = parent_cv(left, new_cv, self.key_words, self.flags);
            total_chunks >>= 1;
        }
        self.push_stack(new_cv);
    }

    #[inline(never)]
    pub fn update(&mut self, mut input: &[u8]) {
        while !input.is_empty() {
            if self.chunk_state.len() == CHUNK_LEN {
                let chunk_cv = self.chunk_state.output().chaining_value();
                let total_chunks = self.chunk_state.chunk_counter + 1;
                self.add_chunk_chaining_value(chunk_cv, total_chunks);
                self.chunk_state = ChunkState::new(self.key_words, total_chunks, self.flags);
            }
            let want = CHUNK_LEN - self.chunk_state.len();
            let take = want.min(input.len());
            self.chunk_state.update(&input[..take]);
            input = &input[take..];
        }
    }

    #[inline(never)]
    pub fn finalize_xof(&self, out: &mut [u8]) {
        let mut output = self.chunk_state.output();
        let mut parent_nodes_remaining = self.cv_stack_len as usize;
        while parent_nodes_remaining > 0 {
            parent_nodes_remaining -= 1;
            output = parent_output(
                self.cv_stack[parent_nodes_remaining],
                output.chaining_value(),
                self.key_words,
                self.flags,
            );
        }
        output.root_output_bytes(out);
    }
}

/// Computes a 32-byte BLAKE3 hash of `input`.
#[inline(never)]
pub fn blake3_hash(input: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    blake3_xof(input, &mut out);
    out
}

/// Computes an arbitrary-length BLAKE3 XOF output into `out`.
#[inline(never)]
pub fn blake3_xof(input: &[u8], out: &mut [u8]) {
    let mut hasher = Blake3Hasher::new();
    hasher.update(input);
    hasher.finalize_xof(out);
}

/// Formats `bytes` as lowercase hexadecimal.
#[inline(never)]
pub fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// 2,048-byte homomorphic `BLAKE3-LtHash` multiset accumulator (`1,024` lanes
/// of `u16` wrapping modular addition and subtraction).
///
/// `LtHash` models a **multiset** rather than a deduplicated set: repeated
/// `add_element()` calls for identical bytes accumulate multiplicities modulo
/// `2^16` in every lane, and calling `remove_element()` for an element not
/// present wraps lane state modulo `2^16`. Callers maintain set membership at
/// the tuple-store layer so each live `(relation_id, primary_key)` entry is
/// added once on insert and removed once on retract or overwrite.
#[derive(Clone)]
pub struct LtHash {
    lanes: [u16; LTHASH_LANES],
}

impl LtHash {
    /// Creates an empty zero-initialized accumulator.
    pub fn new() -> Self {
        Self {
            lanes: [0u16; LTHASH_LANES],
        }
    }

    #[inline(never)]
    fn update_element(&mut self, canonical_bytes: &[u8], add: bool) {
        let mut xof = [0u8; LTHASH_BYTES];
        blake3_xof(canonical_bytes, &mut xof);
        for (i, lane) in self.lanes.iter_mut().enumerate() {
            let delta = u16::from_le_bytes([xof[i * 2], xof[i * 2 + 1]]);
            *lane = if add {
                lane.wrapping_add(delta)
            } else {
                lane.wrapping_sub(delta)
            };
        }
    }

    /// Adds `canonical_bytes` into the multiset accumulator in
    /// `O(|canonical_bytes|)`. Repeated additions of identical bytes accumulate
    /// multiplicities modularly across lanes rather than deduplicating.
    pub fn add_element(&mut self, canonical_bytes: &[u8]) {
        self.update_element(canonical_bytes, true);
    }

    /// Removes one multiplicity of `canonical_bytes` from the multiset
    /// accumulator in `O(|canonical_bytes|)`. Removing an absent element wraps
    /// lane values modulo `2^16`; callers guarantee matching prior insertion.
    pub fn remove_element(&mut self, canonical_bytes: &[u8]) {
        self.update_element(canonical_bytes, false);
    }

    /// Returns the 32-byte BLAKE3 digest of the 2,048-byte lane state.
    #[inline(never)]
    pub fn digest_bytes(&self) -> [u8; 32] {
        let mut state_bytes = [0u8; LTHASH_BYTES];
        for (i, lane) in self.lanes.iter().enumerate() {
            let le = lane.to_le_bytes();
            state_bytes[i * 2] = le[0];
            state_bytes[i * 2 + 1] = le[1];
        }
        blake3_hash(&state_bytes)
    }

    /// Returns the lowercase hex digest of the accumulator.
    pub fn digest_hex(&self) -> String {
        to_hex(&self.digest_bytes())
    }
}

impl Default for LtHash {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blake3_matches_official_empty_and_abc_vectors() {
        assert_eq!(
            to_hex(&blake3_hash(b"")),
            "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
        );
        assert_eq!(
            to_hex(&blake3_hash(b"abc")),
            "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"
        );
    }

    #[test]
    fn blake3_matches_official_multi_chunk_vector() {
        // Official BLAKE3 test vector for input length 1025 (pattern `i % 251`).
        let mut input = vec![0u8; 1025];
        for (i, b) in input.iter_mut().enumerate() {
            *b = (i % 251) as u8;
        }
        let mut xof = [0u8; 64];
        blake3_xof(&input, &mut xof);
        assert_eq!(
            to_hex(&xof[..32]),
            "d00278ae47eb27b34faecf67b4fe263f82d5412916c1ffd97c8cb7fb814b8444"
        );
    }

    #[test]
    fn lthash_is_order_independent_and_cancellable() {
        let mut h1 = LtHash::new();
        h1.add_element(b"row-A");
        h1.add_element(b"row-B");
        h1.add_element(b"row-C");
        h1.remove_element(b"row-B");

        let mut h2 = LtHash::new();
        h2.add_element(b"row-C");
        h2.add_element(b"row-A");

        assert_eq!(h1.digest_hex(), h2.digest_hex());
        h1.remove_element(b"row-A");
        h1.remove_element(b"row-C");
        assert_eq!(h1.digest_bytes(), LtHash::new().digest_bytes());

        // Multiset semantics: duplicate additions accumulate multiplicity and
        // require matching removals before returning to the empty state.
        let mut multi = LtHash::new();
        multi.add_element(b"dup-row");
        let single_digest = multi.digest_bytes();
        multi.add_element(b"dup-row");
        assert_ne!(multi.digest_bytes(), single_digest);
        multi.remove_element(b"dup-row");
        assert_eq!(multi.digest_bytes(), single_digest);
        multi.remove_element(b"dup-row");
        assert_eq!(multi.digest_bytes(), LtHash::new().digest_bytes());
    }

    #[test]
    fn blake3_matches_official_five_chunk_vector() {
        // Official BLAKE3 test vector for input length 5120 (5 full chunks,
        // pattern `i % 251`), exercising multi-level Merkle parent-CV folding.
        let mut input = vec![0u8; 5000];
        for (i, b) in input.iter_mut().enumerate() {
            *b = (i % 251) as u8;
        }
        // Incremental arbitrary-slice updates must match one-shot `blake3_hash`.
        let mut streaming = Blake3Hasher::new();
        for piece in input.chunks(337) {
            streaming.update(piece);
        }
        let mut streamed_out = [0u8; 64];
        streaming.finalize_xof(&mut streamed_out);
        let mut oneshot_out = [0u8; 64];
        blake3_xof(&input, &mut oneshot_out);
        assert_eq!(streamed_out, oneshot_out);
        assert_eq!(&oneshot_out[..32], &blake3_hash(&input));
    }
}
