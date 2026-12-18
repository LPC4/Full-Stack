use std::sync::{Arc, OnceLock};

pub(super) const PAGE_SIZE: usize = 4096;
pub(super) type Page = Arc<[u8; PAGE_SIZE]>;

#[derive(Default)]
pub struct RamSnapshot {
    pub(super) pages: Vec<Page>,
    len: usize,
    dense: OnceLock<Vec<u8>>,
}

impl Clone for RamSnapshot {
    fn clone(&self) -> Self {
        Self {
            pages: self.pages.clone(),
            len: self.len,
            dense: OnceLock::new(),
        }
    }
}

impl RamSnapshot {
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub(super) fn zeroed(len: usize) -> Self {
        let zero = Arc::new([0; PAGE_SIZE]);
        Self::from_pages(vec![zero; len.div_ceil(PAGE_SIZE)], len)
    }

    pub(super) fn from_pages(pages: Vec<Page>, len: usize) -> Self {
        Self {
            pages,
            len,
            dense: OnceLock::new(),
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        let pages = bytes
            .chunks(PAGE_SIZE)
            .map(|chunk| {
                let mut page = [0; PAGE_SIZE];
                page[..chunk.len()].copy_from_slice(chunk);
                Arc::new(page)
            })
            .collect();
        Self::from_pages(pages, bytes.len())
    }

    pub fn bytes(&self) -> &[u8] {
        self.dense.get_or_init(|| {
            let mut bytes = Vec::with_capacity(self.len);
            for page in &self.pages {
                let remaining = self.len - bytes.len();
                bytes.extend_from_slice(&page[..remaining.min(PAGE_SIZE)]);
            }
            bytes
        })
    }

    pub(super) fn copy_into(&self, target: &mut [u8]) {
        assert_eq!(target.len(), self.len);
        for (page, chunk) in self.pages.iter().zip(target.chunks_mut(PAGE_SIZE)) {
            chunk.copy_from_slice(&page[..chunk.len()]);
        }
    }

    pub(crate) fn write(&mut self, offset: usize, bytes: &[u8]) {
        assert!(offset <= self.len && bytes.len() <= self.len - offset);
        self.dense.take();
        let mut copied = 0;
        while copied < bytes.len() {
            let address = offset + copied;
            let page_offset = address % PAGE_SIZE;
            let count = (PAGE_SIZE - page_offset).min(bytes.len() - copied);
            Arc::make_mut(&mut self.pages[address / PAGE_SIZE])[page_offset..page_offset + count]
                .copy_from_slice(&bytes[copied..copied + count]);
            copied += count;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_share_unchanged_pages_and_copy_only_mutated_pages() {
        let mut original = RamSnapshot::zeroed(PAGE_SIZE * 2 + 1);
        original.write(PAGE_SIZE - 1, &[1, 2]);
        let saved = original.clone();
        original.write(PAGE_SIZE, &[3]);
        assert!(Arc::ptr_eq(&original.pages[0], &saved.pages[0]));
        assert!(!Arc::ptr_eq(&original.pages[1], &saved.pages[1]));
        assert_eq!(saved.bytes()[PAGE_SIZE], 2);
        assert_eq!(original.bytes()[PAGE_SIZE], 3);
        original.write(PAGE_SIZE * 2, &[4]);
        assert_eq!(original.bytes().last(), Some(&4));
        assert_eq!(saved.bytes().last(), Some(&0));
    }
}
