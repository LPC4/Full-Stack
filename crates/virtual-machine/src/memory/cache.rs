//! Configurable set-associative cache with true LRU replacement.
//! Write-back / write-allocate policy for data caches.
//! Multi-byte accesses count one stat per unique cache block, not one per byte.

use crate::error::VmError;
use crate::memory::{MemoryAccess, PeekByteRaw, RamImage, RamSnapshot};

pub struct CacheParams {
    pub size: usize,
    pub block_size: usize,
    pub associativity: usize,
    pub write_back: bool,
    pub read_only: bool,
}

struct CacheLine {
    valid: bool,
    dirty: bool,
    tag: u64,
    data: Vec<u8>,
    lru_age: u64,
}

struct CacheSet {
    ways: Vec<CacheLine>,
}

pub struct Cache<Next: MemoryAccess> {
    params: CacheParams,
    sets: Vec<CacheSet>,
    next: Next,
    stats: CacheStats,
    block_bits: u32,
    set_bits: u32,
    access_tick: u64,
    fill_buffer: Vec<u8>,
}

#[derive(Default, Debug, Clone)]
pub struct CacheStats {
    pub read_hits: u64,
    pub read_misses: u64,
    pub write_hits: u64,
    pub write_misses: u64,
}

impl<Next: MemoryAccess> Cache<Next> {
    pub fn new(params: CacheParams, next: Next) -> Self {
        Self::try_new(params, next).expect("valid cache geometry")
    }

    pub fn try_new(params: CacheParams, next: Next) -> Result<Self, VmError> {
        let stride = params
            .block_size
            .checked_mul(params.associativity)
            .filter(|stride| *stride != 0)
            .ok_or_else(|| VmError::Other("cache geometry is zero or overflows".to_owned()))?;
        let sets = params.size / stride;
        if !params.block_size.is_power_of_two()
            || !sets.is_power_of_two()
            || !params.size.is_multiple_of(stride)
        {
            return Err(VmError::Other(
                "cache block size and set count must be powers of two".to_owned(),
            ));
        }
        let block_bits = params.block_size.ilog2();
        let sets = params.size / (params.block_size * params.associativity);
        let set_bits = sets.ilog2();

        let sets_vec = (0..sets)
            .map(|_| CacheSet {
                ways: (0..params.associativity)
                    .map(|_| CacheLine {
                        valid: false,
                        dirty: false,
                        tag: 0,
                        data: vec![0u8; params.block_size],
                        lru_age: 0,
                    })
                    .collect(),
            })
            .collect();

        let fill_buffer = vec![0; params.block_size];
        Ok(Self {
            params,
            sets: sets_vec,
            next,
            stats: CacheStats::default(),
            block_bits,
            set_bits,
            access_tick: 0,
            fill_buffer,
        })
    }

    pub fn stats(&self) -> &CacheStats {
        &self.stats
    }

    pub fn peek_next(&self) -> &Next {
        &self.next
    }

    pub fn peek_next_mut(&mut self) -> &mut Next {
        &mut self.next
    }

    /// Flush all dirty lines to the next level, then invalidate everything.
    pub fn flush_and_invalidate(&mut self) {
        for set_idx in 0..self.sets.len() {
            for way_idx in 0..self.sets[set_idx].ways.len() {
                let (need_flush, tag) = {
                    let line = &self.sets[set_idx].ways[way_idx];
                    (line.valid && line.dirty, line.tag)
                };
                if need_flush {
                    let data = self.sets[set_idx].ways[way_idx].data.clone();
                    let base = self.line_base_address(tag, set_idx as u64);
                    for (i, &byte) in data.iter().enumerate() {
                        let _ = self.next.write_byte(base + i as u64, byte);
                    }
                }
                let line = &mut self.sets[set_idx].ways[way_idx];
                line.valid = false;
                line.dirty = false;
                line.tag = 0;
                line.lru_age = 0;
            }
        }
        self.stats = CacheStats::default();
        self.access_tick = 0;
    }

    fn address_fields(&self, addr: u64) -> (u64, u64, u64) {
        let tag = addr >> (self.block_bits + self.set_bits);
        let index = (addr >> self.block_bits) & ((1u64 << self.set_bits) - 1);
        let offset = addr & ((1u64 << self.block_bits) - 1);
        (tag, index, offset)
    }

    fn line_base_address(&self, tag: u64, index: u64) -> u64 {
        (tag << (self.block_bits + self.set_bits)) | (index << self.block_bits)
    }

    // Resolve an address to (set_idx, way_idx, was_miss). Misses fetch from the next
    // level and write back dirty victims; hits and fills update the LRU age.
    fn resolve_line(&mut self, addr: u64) -> Result<(usize, usize, bool), VmError> {
        let (tag, index, _) = self.address_fields(addr);
        let set_idx = index as usize;

        // Hit?
        let hit_way = self.sets[set_idx]
            .ways
            .iter()
            .position(|w| w.valid && w.tag == tag);
        if let Some(way_idx) = hit_way {
            self.access_tick += 1;
            self.sets[set_idx].ways[way_idx].lru_age = self.access_tick;
            return Ok((set_idx, way_idx, false));
        }

        // Miss: choose victim (first invalid way, else true LRU with smallest age)
        let victim_idx = {
            let set = &self.sets[set_idx];
            set.ways.iter().position(|w| !w.valid).unwrap_or_else(|| {
                set.ways
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, w)| w.lru_age)
                    .map(|(i, _)| i)
                    .unwrap_or(0)
            })
        };

        // Write back dirty victim
        let need_evict = {
            let line = &self.sets[set_idx].ways[victim_idx];
            line.valid && line.dirty
        };
        if need_evict {
            let tag = self.sets[set_idx].ways[victim_idx].tag;
            let base_old = self.line_base_address(tag, index);
            for (i, &byte) in self.sets[set_idx].ways[victim_idx].data.iter().enumerate() {
                self.next.write_byte(base_old + i as u64, byte)?;
            }
        }

        // Fetch new block from the next level
        let block_mask = !(self.params.block_size as u64 - 1);
        let fetch_base = addr & block_mask;
        for (i, byte) in self.fill_buffer.iter_mut().enumerate() {
            *byte = self.next.read_byte(fetch_base + i as u64)?;
        }

        // Install and assign LRU age
        self.access_tick += 1;
        {
            let line = &mut self.sets[set_idx].ways[victim_idx];
            line.valid = true;
            line.dirty = false;
            line.tag = tag;
            std::mem::swap(&mut line.data, &mut self.fill_buffer);
            line.lru_age = self.access_tick;
        }

        Ok((set_idx, victim_idx, true))
    }

    // --- Internal multi-byte helpers: count one stat per unique cache block touched ---

    fn read_n(&mut self, addr: u64, n: usize) -> Result<u64, VmError> {
        // A power-of-two access aligned to its size never crosses a block, so the
        // aligned 2/4/8-byte case resolves the line once and reads the slice.
        if n > 1 && n <= self.params.block_size && addr & (n as u64 - 1) == 0 {
            let (set_idx, way_idx, miss) = self.resolve_line(addr)?;
            if miss {
                self.stats.read_misses += 1;
            } else {
                self.stats.read_hits += 1;
            }
            let offset = (addr & ((1u64 << self.block_bits) - 1)) as usize;
            let mut buf = [0u8; 8];
            buf[..n].copy_from_slice(&self.sets[set_idx].ways[way_idx].data[offset..offset + n]);
            return Ok(u64::from_le_bytes(buf));
        }

        let block_mask = !((1u64 << self.block_bits) - 1);
        let mut result = 0u64;
        let mut last_block = u64::MAX;
        let mut last_set = 0usize;
        let mut last_way = 0usize;

        for i in 0..n {
            let byte_addr = addr + i as u64;
            let block = byte_addr & block_mask;

            let (set_idx, way_idx) = if block != last_block {
                let (si, wi, miss) = self.resolve_line(byte_addr)?;
                if miss {
                    self.stats.read_misses += 1;
                } else {
                    self.stats.read_hits += 1;
                }
                last_block = block;
                last_set = si;
                last_way = wi;
                (si, wi)
            } else {
                (last_set, last_way)
            };

            let offset = (byte_addr & !block_mask) as usize;
            result |= (self.sets[set_idx].ways[way_idx].data[offset] as u64) << (i * 8);
        }
        Ok(result)
    }

    fn write_n(&mut self, addr: u64, data: u64, n: usize) -> Result<(), VmError> {
        if self.params.read_only {
            return Err(VmError::WriteToRom);
        }

        // Aligned 2/4/8-byte writes stay inside one line: resolve once and, when
        // write-through, issue one sized store instead of a write_byte per byte.
        if n > 1 && n <= self.params.block_size && addr & (n as u64 - 1) == 0 {
            let (set_idx, way_idx, miss) = self.resolve_line(addr)?;
            if miss {
                self.stats.write_misses += 1;
            } else {
                self.stats.write_hits += 1;
            }
            let offset = (addr & ((1u64 << self.block_bits) - 1)) as usize;
            let bytes = data.to_le_bytes();
            self.sets[set_idx].ways[way_idx].data[offset..offset + n].copy_from_slice(&bytes[..n]);

            if self.params.write_back {
                self.sets[set_idx].ways[way_idx].dirty = true;
            } else {
                match n {
                    2 => self.next.write_halfword(addr, data as u16)?,
                    4 => self.next.write_word(addr, data as u32)?,
                    8 => self.next.write_doubleword(addr, data)?,
                    _ => {
                        for i in 0..n {
                            self.next.write_byte(addr + i as u64, bytes[i])?;
                        }
                    }
                }
            }
            return Ok(());
        }

        let block_mask = !((1u64 << self.block_bits) - 1);
        let mut last_block = u64::MAX;
        let mut last_set = 0usize;
        let mut last_way = 0usize;

        for i in 0..n {
            let byte_addr = addr + i as u64;
            let block = byte_addr & block_mask;

            let (set_idx, way_idx) = if block != last_block {
                let (si, wi, miss) = self.resolve_line(byte_addr)?;
                if miss {
                    self.stats.write_misses += 1;
                } else {
                    self.stats.write_hits += 1;
                }
                last_block = block;
                last_set = si;
                last_way = wi;
                (si, wi)
            } else {
                (last_set, last_way)
            };

            let offset = (byte_addr & !block_mask) as usize;
            let byte = ((data >> (i * 8)) & 0xFF) as u8;
            self.sets[set_idx].ways[way_idx].data[offset] = byte;

            if self.params.write_back {
                self.sets[set_idx].ways[way_idx].dirty = true;
            } else {
                self.next.write_byte(byte_addr, byte)?;
            }
        }
        Ok(())
    }
}

impl<Next: MemoryAccess> MemoryAccess for Cache<Next> {
    fn read_byte(&mut self, addr: u64) -> Result<u8, VmError> {
        self.read_n(addr, 1).map(|v| v as u8)
    }

    fn read_halfword(&mut self, addr: u64) -> Result<u16, VmError> {
        self.read_n(addr, 2).map(|v| v as u16)
    }

    fn read_word(&mut self, addr: u64) -> Result<u32, VmError> {
        self.read_n(addr, 4).map(|v| v as u32)
    }

    fn read_doubleword(&mut self, addr: u64) -> Result<u64, VmError> {
        self.read_n(addr, 8)
    }

    fn write_byte(&mut self, addr: u64, data: u8) -> Result<(), VmError> {
        self.write_n(addr, data as u64, 1)
    }

    fn write_halfword(&mut self, addr: u64, data: u16) -> Result<(), VmError> {
        self.write_n(addr, data as u64, 2)
    }

    fn write_word(&mut self, addr: u64, data: u32) -> Result<(), VmError> {
        self.write_n(addr, data as u64, 4)
    }

    fn write_doubleword(&mut self, addr: u64, data: u64) -> Result<(), VmError> {
        self.write_n(addr, data, 8)
    }
}

// --- Snapshot types for the debug UI ---

#[derive(Clone, Debug, Default)]
pub struct CacheParamsSnapshot {
    pub size: usize,
    pub block_size: usize,
    pub associativity: usize,
    pub write_back: bool,
    pub read_only: bool,
}

#[derive(Clone, Debug)]
pub struct CacheLineSnapshot {
    pub valid: bool,
    pub dirty: bool,
    pub tag: u64,
}

#[derive(Clone, Debug, Default)]
pub struct CacheSnapshot {
    pub params: CacheParamsSnapshot,
    pub sets: Vec<Vec<CacheLineSnapshot>>,
    pub stats: CacheStats,
}

impl<Next: MemoryAccess + PeekByteRaw> PeekByteRaw for Cache<Next> {
    fn peek_byte_raw(&self, addr: u64) -> Option<u8> {
        let (tag, index, offset) = self.address_fields(addr);
        let set_idx = index as usize;
        if let Some(set) = self.sets.get(set_idx) {
            for line in &set.ways {
                if line.valid && line.tag == tag {
                    return line.data.get(offset as usize).copied();
                }
            }
        }
        self.next.peek_byte_raw(addr)
    }
}

impl<Next: MemoryAccess + RamImage> RamImage for Cache<Next> {
    fn snapshot_ram(&self) -> RamSnapshot {
        let mut snapshot = self.next.snapshot_ram();
        let base = self.next.ram_base();
        for (set_idx, set) in self.sets.iter().enumerate() {
            for line in &set.ways {
                if line.valid && line.dirty {
                    let address = self.line_base_address(line.tag, set_idx as u64);
                    if address >= base {
                        let offset = (address - base) as usize;
                        if offset <= self.ram_len() && line.data.len() <= self.ram_len() - offset {
                            snapshot.write(offset, &line.data);
                        }
                    }
                }
            }
        }
        snapshot
    }

    fn load_snapshot(&mut self, snapshot: &RamSnapshot) {
        self.next.load_snapshot(snapshot);
        self.invalidate_lines();
    }
    fn ram_len(&self) -> usize {
        self.next.ram_len()
    }
    fn ram_base(&self) -> u64 {
        self.next.ram_base()
    }
    fn write_image_into(&self, buf: &mut [u8]) {
        // Deeper (older) levels first, then overlay this level's dirty lines so
        // nearer (newer) data wins.
        self.next.write_image_into(buf);
        let base = self.next.ram_base();
        for (set_idx, set) in self.sets.iter().enumerate() {
            for line in &set.ways {
                if line.valid && line.dirty {
                    let addr = self.line_base_address(line.tag, set_idx as u64);
                    let off = addr.wrapping_sub(base) as usize;
                    if addr >= base && off + line.data.len() <= buf.len() {
                        buf[off..off + line.data.len()].copy_from_slice(&line.data);
                    }
                }
            }
        }
    }
    fn load_image(&mut self, bytes: &[u8]) {
        self.next.load_image(bytes);
        self.invalidate_lines();
    }
}

impl<Next: MemoryAccess> Cache<Next> {
    fn invalidate_lines(&mut self) {
        for set in &mut self.sets {
            for line in &mut set.ways {
                line.valid = false;
                line.dirty = false;
                line.tag = 0;
                line.lru_age = 0;
            }
        }
    }
}

impl<Next: MemoryAccess> Cache<Next> {
    pub fn snapshot(&self) -> CacheSnapshot {
        let sets = self
            .sets
            .iter()
            .map(|s| {
                s.ways
                    .iter()
                    .map(|w| CacheLineSnapshot {
                        valid: w.valid,
                        dirty: w.dirty,
                        tag: w.tag,
                    })
                    .collect()
            })
            .collect();

        CacheSnapshot {
            params: CacheParamsSnapshot {
                size: self.params.size,
                block_size: self.params.block_size,
                associativity: self.params.associativity,
                write_back: self.params.write_back,
                read_only: self.params.read_only,
            },
            sets,
            stats: self.stats.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::ram::Ram;

    fn make_cache() -> Cache<Ram> {
        let ram = Ram::new(0x8000_0000, 64 * 1024);
        let params = CacheParams {
            size: 1024,
            block_size: 64,
            associativity: 2,
            write_back: true,
            read_only: false,
        };
        Cache::new(params, ram)
    }

    // The aligned fast path must produce the same bytes as a byte-by-byte access.
    #[test]
    fn configurable_geometry_is_validated_and_small_blocks_span_accesses() {
        for (size, block_size, associativity) in
            [(64, 0, 1), (64, 24, 1), (64, 8, 0), (48, 8, 1), (65, 8, 1)]
        {
            assert!(
                Cache::try_new(
                    CacheParams {
                        size,
                        block_size,
                        associativity,
                        write_back: true,
                        read_only: false
                    },
                    crate::memory::ram::Ram::new(0, 128)
                )
                .is_err()
            );
        }
        let mut cache = Cache::try_new(
            CacheParams {
                size: 64,
                block_size: 2,
                associativity: 1,
                write_back: true,
                read_only: false,
            },
            crate::memory::ram::Ram::new(0, 128),
        )
        .expect("small blocks");
        cache
            .write_doubleword(0, 0x1234_5678_9abc_def0)
            .expect("write spans blocks");
        assert_eq!(
            cache.read_doubleword(0).expect("read spans blocks"),
            0x1234_5678_9abc_def0
        );
    }

    #[test]
    fn aligned_fast_path_roundtrip() {
        let mut c = make_cache();
        let base = 0x8000_0040; // line-aligned

        c.write_doubleword(base, 0x0102_0304_0506_0708).unwrap();
        c.write_word(base + 8, 0xAABB_CCDD).unwrap();
        c.write_halfword(base + 12, 0xBEEF).unwrap();

        assert_eq!(c.read_doubleword(base).unwrap(), 0x0102_0304_0506_0708);
        assert_eq!(c.read_word(base + 8).unwrap(), 0xAABB_CCDD);
        assert_eq!(c.read_halfword(base + 12).unwrap(), 0xBEEF);

        // Byte view must agree with the wide stores (little-endian).
        assert_eq!(c.read_byte(base).unwrap(), 0x08);
        assert_eq!(c.read_byte(base + 7).unwrap(), 0x01);
    }

    // A doubleword straddling two lines uses the slow path; verify it still works.
    #[test]
    fn line_crossing_unaligned_access() {
        let mut c = make_cache();
        let addr = 0x8000_003E; // 2 bytes before a 64-byte line boundary

        c.write_doubleword(addr, 0x1122_3344_5566_7788).unwrap();
        assert_eq!(c.read_doubleword(addr).unwrap(), 0x1122_3344_5566_7788);
    }

    // Write-through must mirror the wide store into the next level exactly once.
    #[test]
    fn write_through_propagates_to_next() {
        let ram = Ram::new(0x8000_0000, 64 * 1024);
        let params = CacheParams {
            size: 1024,
            block_size: 64,
            associativity: 2,
            write_back: false,
            read_only: false,
        };
        let mut c = Cache::new(params, ram);
        let base = 0x8000_0080;

        c.write_doubleword(base, 0xDEAD_BEEF_CAFE_F00D).unwrap();
        assert_eq!(
            c.peek_next().peek_byte_raw(base),
            Some(0x0D),
            "low byte should be written through immediately"
        );
        assert_eq!(c.peek_next().peek_byte_raw(base + 7), Some(0xDE));
    }

    // The RAM image overlays dirty (write-back) cache lines that RAM has not seen.
    #[test]
    fn ram_image_overlays_dirty_write_back_lines() {
        let ram = Ram::new(0x8000_0000, 64 * 1024);
        let params = CacheParams {
            size: 1024,
            block_size: 64,
            associativity: 2,
            write_back: true,
            read_only: false,
        };
        let mut c = Cache::new(params, ram);
        let base = 0x8000_0000;
        // This write stays dirty in the cache; the underlying RAM is still zero.
        c.write_doubleword(base + 8, 0x0102_0304_0506_0708).unwrap();
        assert_eq!(c.peek_next().peek_byte_raw(base + 8), Some(0));

        let mut img = vec![0u8; c.ram_len()];
        c.write_image_into(&mut img);
        assert_eq!(&img[8..16], &[8, 7, 6, 5, 4, 3, 2, 1]);
    }

    // Loading an image replaces RAM and drops cache lines cold (no writeback).
    #[test]
    fn load_image_replaces_ram_and_invalidates() {
        let ram = Ram::new(0x8000_0000, 4096);
        let params = CacheParams {
            size: 1024,
            block_size: 64,
            associativity: 2,
            write_back: true,
            read_only: false,
        };
        let mut c = Cache::new(params, ram);
        let base = 0x8000_0000;
        c.write_byte(base, 0xEE).unwrap(); // dirty line that must NOT survive

        let mut img = vec![0u8; c.ram_len()];
        img[0] = 0x11;
        img[100] = 0x22;
        c.load_image(&img);
        // Dirty line dropped, restored RAM authoritative on the next read.
        assert_eq!(c.read_byte(base).unwrap(), 0x11);
        assert_eq!(c.read_byte(base + 100).unwrap(), 0x22);
    }
}
