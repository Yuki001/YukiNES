//! Writable cartridge images backed by the original ROM and 4 KiB replacement pages.

use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};
use std::collections::BTreeMap;

const FLASH_PAGE_SIZE: usize = 4096;
// Negative as a signed length, so it cannot collide with a legacy sized image.
const DELTA_TAG: &[u8; 4] = b"FPD\xff";

/// Sparse 4 KiB page overlay over an immutable ROM buffer so flash writes and
/// erases are cleanly isolated for both save-state rollbacks and battery saves.
#[derive(Clone, Debug, Default)]
pub(crate) struct FlashOverlay {
    pages: BTreeMap<u32, Box<[u8; FLASH_PAGE_SIZE]>>,
}

impl FlashOverlay {
    pub(crate) fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    pub(crate) fn read(&self, base: &[u8], addr: usize) -> u8 {
        if base.is_empty() {
            return 0;
        }
        let abs = if addr < base.len() {
            addr
        } else {
            addr % base.len()
        };
        if self.pages.is_empty() {
            return base[abs];
        }
        let page_idx = (abs / FLASH_PAGE_SIZE) as u32;
        if let Some(page) = self.pages.get(&page_idx) {
            page[abs & (FLASH_PAGE_SIZE - 1)]
        } else {
            base[abs]
        }
    }

    fn ensure_page_mut(&mut self, base: &[u8], page_idx: u32) -> &mut [u8; FLASH_PAGE_SIZE] {
        self.pages.entry(page_idx).or_insert_with(|| {
            let mut buf = Box::new([0xFFu8; FLASH_PAGE_SIZE]);
            let start = (page_idx as usize) * FLASH_PAGE_SIZE;
            if start < base.len() {
                let len = (base.len() - start).min(FLASH_PAGE_SIZE);
                buf[..len].copy_from_slice(&base[start..start + len]);
            }
            buf
        })
    }

    pub(crate) fn write_byte(&mut self, base: &[u8], addr: usize, value: u8) {
        if addr < base.len() && self.read(base, addr) != value {
            let page = self.ensure_page_mut(base, (addr / FLASH_PAGE_SIZE) as u32);
            page[addr % FLASH_PAGE_SIZE] = value;
        }
    }

    pub(crate) fn program_byte(&mut self, base: &[u8], addr: usize, value: u8) {
        if addr >= base.len() {
            return;
        }
        let page_idx = (addr / FLASH_PAGE_SIZE) as u32;
        let off = addr & (FLASH_PAGE_SIZE - 1);
        let page = self.ensure_page_mut(base, page_idx);
        page[off] &= value;
    }

    pub(crate) fn erase_range(&mut self, base: &[u8], start: usize, end: usize) {
        let end = end.min(base.len());
        if start >= end {
            return;
        }
        let first_page = start / FLASH_PAGE_SIZE;
        let last_page = (end - 1) / FLASH_PAGE_SIZE;
        for p in first_page..=last_page {
            let p_start = p * FLASH_PAGE_SIZE;
            let lo = start.saturating_sub(p_start);
            let hi = (end - p_start).min(FLASH_PAGE_SIZE);
            if lo == 0 && hi == FLASH_PAGE_SIZE {
                self.pages
                    .insert(p as u32, Box::new([0xFFu8; FLASH_PAGE_SIZE]));
            } else {
                let page = self.ensure_page_mut(base, p as u32);
                page[lo..hi].fill(0xFF);
            }
        }
    }

    pub(crate) fn save_state(&self, w: &mut StateWriter) {
        w.write_u32(self.pages.len() as u32);
        for (&page_idx, data) in &self.pages {
            w.write_u32(page_idx);
            w.write_bytes(data.as_slice());
        }
    }

    pub(crate) fn load_state(
        &mut self,
        r: &mut StateReader<'_>,
        max_rom_len: usize,
    ) -> Result<(), EmuError> {
        let count = r.read_u32()? as usize;
        let max_pages = max_rom_len.div_ceil(FLASH_PAGE_SIZE);
        if count > max_pages {
            return Err(EmuError::corrupt_state(
                "Flash overlay page count exceeds ROM size.",
            ));
        }
        let mut pages = BTreeMap::new();
        for _ in 0..count {
            let page_idx = r.read_u32()?;
            if (page_idx as usize) >= max_pages {
                return Err(EmuError::corrupt_state(
                    "Flash overlay page index out of bounds.",
                ));
            }
            let mut buf = Box::new([0u8; FLASH_PAGE_SIZE]);
            r.read_into(buf.as_mut_slice())?;
            if pages.insert(page_idx, buf).is_some() {
                return Err(EmuError::corrupt_state("Duplicate flash page."));
            }
        }
        self.pages = pages;
        Ok(())
    }

    /// Convert flat battery images and older states once, at import time.
    pub(crate) fn difference(base: &[u8], image: &[u8]) -> Self {
        debug_assert_eq!(base.len(), image.len());
        let mut delta = Self::default();
        for (i, (original, current)) in base
            .chunks(FLASH_PAGE_SIZE)
            .zip(image.chunks(FLASH_PAGE_SIZE))
            .enumerate()
        {
            if original != current {
                let mut page = Box::new([0xff; FLASH_PAGE_SIZE]);
                page[..current.len()].copy_from_slice(current);
                delta.pages.insert(i as u32, page);
            }
        }
        delta
    }

    pub(crate) fn apply(&self, image: &mut [u8]) {
        for (&index, page) in &self.pages {
            let dst = &mut image[index as usize * FLASH_PAGE_SIZE..];
            let n = dst.len().min(FLASH_PAGE_SIZE);
            dst[..n].copy_from_slice(&page[..n]);
        }
    }

    pub(crate) fn save_tagged(&self, w: &mut StateWriter, crc: u32) {
        w.write_bytes(DELTA_TAG);
        w.write_u32(crc);
        self.save_state(w);
    }

    pub(crate) fn load_tagged(
        &mut self,
        r: &mut StateReader<'_>,
        base: &[u8],
        crc: u32,
    ) -> EmuResult<()> {
        if r.consume_prefix(DELTA_TAG) {
            if r.read_u32()? != crc {
                return Err(EmuError::corrupt_state(
                    "Flash state belongs to another ROM.",
                ));
            }
            self.load_state(r, base.len())
        } else {
            let image = r.read_sized_bytes()?;
            if image.len() != base.len() {
                return Err(EmuError::corrupt_state("Incorrect legacy flash size."));
            }
            *self = Self::difference(base, image);
            Ok(())
        }
    }
}

/// Boards whose battery format is a flat image must also be able to export it
/// without borrowing the cartridge from the host.
pub(crate) struct FlashImage {
    base: Vec<u8>,
    changes: FlashOverlay,
    crc: u32,
}

impl FlashImage {
    pub(crate) fn new(base: Vec<u8>, crc: u32) -> Self {
        Self {
            base,
            changes: FlashOverlay::default(),
            crc,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.base.len()
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.base.is_empty()
    }
    pub(crate) fn read(&self, addr: usize) -> u8 {
        if addr < self.base.len() {
            self.changes.read(&self.base, addr)
        } else {
            0
        }
    }
    pub(crate) fn write(&mut self, addr: usize, value: u8) {
        self.changes.write_byte(&self.base, addr, value);
    }
    pub(crate) fn erase(&mut self, start: usize, end: usize) {
        self.changes.erase_range(&self.base, start, end);
    }

    pub(crate) fn clear_changes(&mut self) {
        self.changes = FlashOverlay::default();
    }

    pub(crate) fn export(&self) -> Vec<u8> {
        let mut image = self.base.clone();
        self.changes.apply(&mut image);
        image
    }

    pub(crate) fn import(&mut self, image: &[u8]) {
        if image.len() == self.len() {
            self.changes = FlashOverlay::difference(&self.base, image);
        }
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        self.changes.save_tagged(w, self.crc);
    }

    pub(crate) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.changes.load_tagged(r, &self.base, self.crc)
    }
}
