//! ELF (Executable and Linkable Format) parser for RV64.
//!
//! This module parses ELF-64 images and extracts load segments and entry point
//! information for loading into the virtual machine's memory.

use crate::error::VmError;

/// Parsed ELF image with load segments and entry point
#[derive(Debug)]
pub struct ParsedElf {
    pub entry_point: u64,
    pub load_segments: Vec<ElfLoadSegment>,
}

/// A loadable segment from an ELF `PT_LOAD` program header
#[derive(Debug)]
pub struct ElfLoadSegment {
    pub offset: u64,
    pub vaddr: u64,
    pub file_size: u64,
    pub mem_size: u64,
}

impl ParsedElf {
    /// Parse an ELF-64 image from raw bytes, erroring on any format violation.
    pub fn parse(bytes: &[u8]) -> Result<Self, VmError> {
        const ELF_MAGIC: &[u8; 4] = b"\x7fELF";
        const ELFCLASS64: u8 = 2;
        const ELFDATA2LSB: u8 = 1;
        const PT_LOAD: u32 = 1;

        if bytes.len() < 64 {
            return Err(VmError::Other("ELF image is too small".to_owned()));
        }
        if &bytes[0..4] != ELF_MAGIC {
            return Err(VmError::Other("ELF magic header missing".to_owned()));
        }
        if bytes[4] != ELFCLASS64 {
            return Err(VmError::Other("ELF image is not 64-bit".to_owned()));
        }
        if bytes[5] != ELFDATA2LSB {
            return Err(VmError::Other("ELF image is not little-endian".to_owned()));
        }
        if bytes[6] != 1
            || read_u32(bytes, 20)? != 1
            || read_u16(bytes, 16)? != 2
            || read_u16(bytes, 18)? != 243
            || read_u16(bytes, 52)? != 64
        {
            return Err(VmError::Other(
                "unsupported ELF version, machine, type, or header size".to_owned(),
            ));
        }

        let entry_point = read_u64(bytes, 24)?;
        let phoff = read_u64(bytes, 32)?;
        let phentsize = read_u16(bytes, 54)? as u64;
        let phnum = read_u16(bytes, 56)? as u64;

        if phentsize < 56 {
            return Err(VmError::Other(
                "ELF program header size is invalid".to_owned(),
            ));
        }

        let mut load_segments = Vec::new();
        for i in 0..phnum {
            let base = phoff
                .checked_add(i * phentsize)
                .ok_or_else(|| VmError::Other("ELF program header overflow".to_owned()))?;
            let ph = usize::try_from(base).map_err(|_| {
                VmError::Other("ELF program header outside host address space".to_owned())
            })?;
            let end = ph
                .checked_add(phentsize as usize)
                .ok_or_else(|| VmError::Other("ELF program header slice overflow".to_owned()))?;
            let header = bytes
                .get(ph..end)
                .ok_or_else(|| VmError::Other("ELF program header outside file".to_owned()))?;

            let p_type = read_u32(header, 0)?;
            if p_type != PT_LOAD {
                continue;
            }

            let segment = ElfLoadSegment {
                offset: read_u64(header, 8)?,
                vaddr: read_u64(header, 16)?,
                file_size: read_u64(header, 32)?,
                mem_size: read_u64(header, 40)?,
            };
            if segment.file_size > segment.mem_size
                || segment.vaddr.checked_add(segment.mem_size).is_none()
                || segment
                    .offset
                    .checked_add(segment.file_size)
                    .is_none_or(|end| end > bytes.len() as u64)
            {
                return Err(VmError::Other("invalid ELF load segment range".to_owned()));
            }
            load_segments.push(segment);
        }

        if load_segments.is_empty() {
            return Err(VmError::Other(
                "ELF contains no PT_LOAD segments".to_owned(),
            ));
        }
        if entry_point & 3 != 0
            || !load_segments.iter().any(|segment| {
                entry_point >= segment.vaddr && entry_point - segment.vaddr < segment.mem_size
            })
        {
            return Err(VmError::Other(
                "ELF entry is misaligned or outside load segments".to_owned(),
            ));
        }

        Ok(Self {
            entry_point,
            load_segments,
        })
    }
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, VmError> {
    let end = offset
        .checked_add(2)
        .ok_or_else(|| VmError::Other("ELF read overflow".to_owned()))?;
    let slice = bytes
        .get(offset..end)
        .ok_or_else(|| VmError::Other("ELF read out of bounds".to_owned()))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, VmError> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| VmError::Other("ELF read overflow".to_owned()))?;
    let slice = bytes
        .get(offset..end)
        .ok_or_else(|| VmError::Other("ELF read out of bounds".to_owned()))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_u64(bytes: &[u8], offset: usize) -> Result<u64, VmError> {
    let end = offset
        .checked_add(8)
        .ok_or_else(|| VmError::Other("ELF read overflow".to_owned()))?;
    let slice = bytes
        .get(offset..end)
        .ok_or_else(|| VmError::Other("ELF read out of bounds".to_owned()))?;
    Ok(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

/// Align a value up to the nearest multiple of alignment
pub fn align_up(value: u64, alignment: u64) -> u64 {
    let alignment = alignment.max(1);
    (value + alignment - 1) & !(alignment - 1)
}
