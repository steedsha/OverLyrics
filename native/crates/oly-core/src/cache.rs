//! Bounded caches and temporary-bitmap accounting.
//!
//! Two different budgets live here and they must never be conflated:
//!
//! * [`CoverCache`] bounds the *encoded* cover images (the legacy limit is 64
//!   entries and 24 MiB). It says nothing about decoded pixels or GPU textures.
//! * [`TextureCache`] bounds *GPU texture bytes* keyed by a content signature.
//!   Task 9's video decoder and Task 10's scene renderer take a budget from
//!   here rather than inventing a second accounting scheme.
//!
//! [`BitmapLedger`] exists so a preparation pass can prove it released every
//! CPU bitmap it allocated: the background path decodes, pads, blurs and
//! downsamples a cover, and a missed `free` there is exactly the kind of
//! "accumulated temporary bitmap" the acceptance plan forbids.

use std::collections::{BTreeMap, HashMap};

/// Legacy cover-cache limits, kept identical to the shipped application.
pub const COVER_CACHE_ITEMS: usize = 64;
pub const COVER_CACHE_BYTES: u64 = 24 * 1024 * 1024;

pub use oly_contracts::video::{VIDEO_MAX_PENDING_SAMPLES, video_nv12_bytes};

/// Size of one 1080x1080 NV12 frame in bytes (Y plane + packed UV plane).
pub const VIDEO_NV12_BYTES_1080P: u64 = 1080 * 1080 * 3 / 2;

/// The pending-sample byte budget for a video of this size: the queue bound
/// expressed in NV12 bytes. Task 10 wires this into the scene renderer's
/// allocation; the decoder charges exactly this against [`TextureCache`].
pub fn video_sample_budget(width: u32, height: u32) -> u64 {
    video_nv12_bytes(width, height) * VIDEO_MAX_PENDING_SAMPLES as u64
}

/// Counters shared by every cache in this module.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub items: usize,
    pub bytes: u64,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub insertions: u64,
    /// Insertions refused because a single entry exceeded the whole byte
    /// budget. An insert that cannot evict anything (every resident entry
    /// pinned) is not refused — it leaves the cache observably over budget.
    pub refusals: u64,
}

#[derive(Clone, Copy, Debug)]
struct Node {
    key: u64,
    bytes: u64,
    pins: u32,
    prev: Option<usize>,
    next: Option<usize>,
}

/// A byte- and item-bounded O(1) LRU cache backed by an arena-linked list.
///
/// Pinning keeps an entry resident across a frame even when it is the least
/// recently used one: a glyph tile or a video frame that the current frame is
/// about to sample must not disappear from under the draw call.
#[derive(Debug, Default)]
pub struct TextureCache {
    max_items: usize,
    max_bytes: u64,
    used_bytes: u64,
    index: HashMap<u64, usize>,
    nodes: Vec<Option<Node>>,
    free: Vec<usize>,
    /// Most recently used node index.
    head: Option<usize>,
    /// Least recently used node index.
    tail: Option<usize>,
    stats: CacheStats,
}

impl TextureCache {
    /// `max_items == 0` means "no item limit"; `max_bytes == 0` means "no byte
    /// limit". A cache with both at zero is therefore unbounded, which only
    /// makes sense for a table the caller sizes by construction.
    pub fn new(max_items: usize, max_bytes: u64) -> Self {
        Self {
            max_items,
            max_bytes,
            ..Self::default()
        }
    }

    pub fn stats(&self) -> CacheStats {
        let mut stats = self.stats;
        stats.items = self.index.len();
        stats.bytes = self.used_bytes;
        stats
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    pub fn used_bytes(&self) -> u64 {
        self.used_bytes
    }

    pub fn contains(&self, key: u64) -> bool {
        self.index.contains_key(&key)
    }

    /// True when pinned entries currently hold the cache above its configured
    /// item or byte limit.
    pub fn is_over_budget(&self) -> bool {
        (self.max_items > 0 && self.index.len() > self.max_items)
            || (self.max_bytes > 0 && self.used_bytes > self.max_bytes)
    }

    #[inline]
    fn unlink(&mut self, idx: usize) {
        let (prev, next) = {
            let n = self.nodes[idx].as_mut().expect("live LRU node");
            let p = n.prev.take();
            let nx = n.next.take();
            (p, nx)
        };
        if let Some(p) = prev {
            self.nodes[p].as_mut().expect("live prev node").next = next;
        } else {
            self.head = next;
        }
        if let Some(nx) = next {
            self.nodes[nx].as_mut().expect("live next node").prev = prev;
        } else {
            self.tail = prev;
        }
    }

    #[inline]
    fn push_head(&mut self, idx: usize) {
        let old_head = self.head;
        {
            let n = self.nodes[idx].as_mut().expect("live LRU node");
            n.prev = None;
            n.next = old_head;
        }
        if let Some(h) = old_head {
            self.nodes[h].as_mut().expect("live head node").prev = Some(idx);
        } else {
            self.tail = Some(idx);
        }
        self.head = Some(idx);
    }

    #[inline]
    fn move_to_head(&mut self, idx: usize) {
        if self.head == Some(idx) {
            return;
        }
        self.unlink(idx);
        self.push_head(idx);
    }

    fn remove_idx(&mut self, idx: usize) -> Node {
        self.unlink(idx);
        let node = self.nodes[idx].take().expect("live LRU node");
        self.free.push(idx);
        node
    }

    /// Records a hit and marks the entry as most recently used. Returns the
    /// stored size so the caller can rebuild its own bookkeeping.
    pub fn touch(&mut self, key: u64) -> Option<u64> {
        if let Some(&idx) = self.index.get(&key) {
            self.move_to_head(idx);
            let bytes = self.nodes[idx].as_ref().expect("live LRU node").bytes;
            self.stats.hits += 1;
            Some(bytes)
        } else {
            self.stats.misses += 1;
            None
        }
    }

    pub fn pin(&mut self, key: u64) -> bool {
        if let Some(&idx) = self.index.get(&key) {
            if let Some(node) = self.nodes[idx].as_mut() {
                node.pins = node.pins.saturating_add(1);
                return true;
            }
        }
        false
    }

    pub fn unpin(&mut self, key: u64) -> bool {
        if let Some(&idx) = self.index.get(&key) {
            if let Some(node) = self.nodes[idx].as_mut() {
                node.pins = node.pins.saturating_sub(1);
                return true;
            }
        }
        false
    }

    /// Inserts `bytes` under `key`, evicting unpinned LRU entries until the
    /// budget fits. An existing key is replaced in place.
    pub fn insert(&mut self, key: u64, bytes: u64) -> bool {
        if let Some(old_idx) = self.index.remove(&key) {
            let old = self.remove_idx(old_idx);
            self.used_bytes -= old.bytes;
        }
        if self.max_bytes > 0 && bytes > self.max_bytes {
            self.stats.refusals += 1;
            return false;
        }
        let Some(next_used) = self.used_bytes.checked_add(bytes) else {
            self.stats.refusals += 1;
            return false;
        };
        self.used_bytes = next_used;
        let node = Node {
            key,
            bytes,
            pins: 1, // protect newcomer during its own eviction pass
            prev: None,
            next: None,
        };
        let idx = if let Some(slot) = self.free.pop() {
            self.nodes[slot] = Some(node);
            slot
        } else {
            self.nodes.push(Some(node));
            self.nodes.len() - 1
        };
        self.push_head(idx);
        self.index.insert(key, idx);
        self.stats.insertions += 1;

        self.evict_to_budget();
        if let Some(n) = self.nodes[idx].as_mut() {
            n.pins = n.pins.saturating_sub(1);
        }
        self.index.contains_key(&key)
    }

    /// Drops unpinned entries, least recently used first, until both limits
    /// hold. Pinned entries are never touched, so an over-budget cache with
    /// pinned entries stays over budget until they are unpinned.
    pub fn evict_to_budget(&mut self) {
        let mut cursor = self.tail;
        while let Some(idx) = cursor {
            let over_items = self.max_items > 0 && self.index.len() > self.max_items;
            let over_bytes = self.max_bytes > 0 && self.used_bytes > self.max_bytes;
            if !over_items && !over_bytes {
                return;
            }
            let (prev, pins, key) = {
                let n = self.nodes[idx].as_ref().expect("live LRU node");
                (n.prev, n.pins, n.key)
            };
            cursor = prev;
            if pins == 0 {
                self.index.remove(&key);
                let evicted = self.remove_idx(idx);
                self.used_bytes = self.used_bytes.saturating_sub(evicted.bytes);
                self.stats.evictions += 1;
            }
        }
    }

    pub fn remove(&mut self, key: u64) -> Option<u64> {
        let idx = self.index.remove(&key)?;
        let node = self.remove_idx(idx);
        self.used_bytes = self.used_bytes.saturating_sub(node.bytes);
        Some(node.bytes)
    }

    /// Drops every entry, pinned or not. Used at teardown; the returned byte
    /// count is what the caller had outstanding.
    pub fn clear(&mut self) -> u64 {
        let bytes = self.used_bytes;
        self.index.clear();
        self.nodes.clear();
        self.free.clear();
        self.head = None;
        self.tail = None;
        self.used_bytes = 0;
        bytes
    }
}

/// The encoded-cover cache with the shipped limits.
pub fn cover_cache() -> TextureCache {
    TextureCache::new(COVER_CACHE_ITEMS, COVER_CACHE_BYTES)
}

/// Handle to one ledger allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TempBitmap(pub u64);

/// Counts live CPU bitmaps and their bytes.
///
/// The renderer must not retain decoded covers or intermediate blur canvases
/// between frames; this ledger is how the background tests assert that.
#[derive(Debug, Default)]
pub struct BitmapLedger {
    next: u64,
    open: BTreeMap<u64, u64>,
    live_bytes: u64,
    peak_count: usize,
    peak_bytes: u64,
    created: u64,
    freed: u64,
}

impl BitmapLedger {
    pub fn alloc(&mut self, bytes: u64) -> TempBitmap {
        self.next += 1;
        self.open.insert(self.next, bytes);
        self.live_bytes += bytes;
        self.peak_count = self.peak_count.max(self.open.len());
        self.peak_bytes = self.peak_bytes.max(self.live_bytes);
        self.created += 1;
        TempBitmap(self.next)
    }

    /// Returns false when the handle was already freed, so a double free is
    /// visible instead of silently shrinking the counter twice.
    pub fn free(&mut self, handle: TempBitmap) -> bool {
        match self.open.remove(&handle.0) {
            Some(bytes) => {
                self.live_bytes -= bytes;
                self.freed += 1;
                true
            }
            None => false,
        }
    }

    pub fn live(&self) -> usize {
        self.open.len()
    }

    pub fn live_bytes(&self) -> u64 {
        self.live_bytes
    }

    pub fn peak(&self) -> usize {
        self.peak_count
    }

    pub fn peak_bytes(&self) -> u64 {
        self.peak_bytes
    }

    pub fn created(&self) -> u64 {
        self.created
    }

    pub fn already_freed(&self) -> u64 {
        self.freed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cover_cache_keeps_the_legacy_limits() {
        let cache = cover_cache();
        assert_eq!(cache.max_items, 64);
        assert_eq!(cache.max_bytes, 24 * 1024 * 1024);
    }

    #[test]
    fn the_least_recently_used_entry_is_evicted_first() {
        let mut cache = TextureCache::new(4, 0);
        for key in 0..4 {
            assert!(cache.insert(key, 10));
        }
        assert!(cache.touch(0).is_some());
        assert!(cache.insert(4, 10));
        assert!(!cache.contains(1), "the untouched oldest entry should go");
        assert!(cache.contains(0));
        assert_eq!(cache.stats().evictions, 1);
    }

    #[test]
    fn pinned_entries_survive_a_newcomer_and_the_overflow_is_visible() {
        let mut cache = TextureCache::new(2, 0);
        cache.insert(1, 10);
        cache.insert(2, 10);
        assert!(cache.pin(1));
        assert!(cache.pin(2));
        assert!(cache.insert(3, 10));
        assert_eq!(cache.len(), 3, "nothing unpinned was available to drop");
        assert_eq!(cache.used_bytes(), 30);
        assert!(cache.unpin(1));
        assert!(cache.unpin(2));
        cache.evict_to_budget();
        assert_eq!(cache.len(), 2);
        assert!(cache.contains(3));
    }

    #[test]
    fn an_entry_larger_than_the_whole_budget_is_refused() {
        let mut cache = TextureCache::new(0, 100);
        assert!(!cache.insert(1, 101));
        assert_eq!(cache.used_bytes(), 0);
        assert_eq!(cache.stats().refusals, 1);
    }

    #[test]
    fn replacing_a_key_does_not_double_count_its_bytes() {
        let mut cache = TextureCache::new(0, 1000);
        cache.insert(7, 100);
        cache.insert(7, 40);
        assert_eq!(cache.used_bytes(), 40);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn clearing_returns_the_outstanding_byte_count() {
        let mut cache = TextureCache::new(0, 1000);
        cache.insert(1, 10);
        cache.insert(2, 20);
        assert_eq!(cache.clear(), 30);
        assert_eq!(cache.used_bytes(), 0);
        assert!(cache.is_empty());
    }

    #[test]
    fn the_bitmap_ledger_tracks_peak_and_returns_to_zero() {
        let mut ledger = BitmapLedger::default();
        let a = ledger.alloc(100);
        let b = ledger.alloc(200);
        assert_eq!(ledger.live(), 2);
        assert_eq!(ledger.peak_bytes(), 300);
        assert!(ledger.free(a));
        assert!(!ledger.free(a), "a double free must not count twice");
        assert!(ledger.free(b));
        assert_eq!(ledger.live(), 0);
        assert_eq!(ledger.live_bytes(), 0);
        assert_eq!(ledger.created(), 2);
        assert_eq!(ledger.already_freed(), 2);
    }

    #[test]
    fn insert_refuses_u64_byte_overflow_without_corrupting_accounting() {
        let mut cache = TextureCache::new(0, 0);
        assert!(cache.insert(1, u64::MAX - 10));
        assert!(!cache.insert(2, 20));
        assert_eq!(cache.used_bytes(), u64::MAX - 10);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.stats().refusals, 1);
    }
}
