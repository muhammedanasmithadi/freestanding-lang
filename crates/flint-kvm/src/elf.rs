//! Read a 64-bit ELF from a file and place its loadable segments in guest RAM.
//!
//! The loader supports exactly one shape: a little endian ELFCLASS64 image for
//! x86-64, which is the only shape the driver links. Anything else is refused
//! before a single byte moves.

use std::fs;
use std::path::Path;

/// `ELFMAG`.
const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];
/// `ELFCLASS64`.
const ELFCLASS64: u8 = 2;
/// `ELFDATA2LSB`.
const ELFDATA2LSB: u8 = 1;
/// `EM_X86_64`.
const EM_X86_64: u16 = 0x3e;
/// `PT_LOAD`.
const PT_LOAD: u32 = 1;

/// The ELF header, as the 64 bytes at the start of the file.
#[repr(C)]
#[derive(Clone, Copy)]
struct Elf64Header {
    /// The magic and the class, which the loader checks before anything else.
    ident: [u8; 16],
    e_type: u16,
    e_machine: u16,
    e_version: u32,
    /// Where the CPU starts.
    e_entry: u64,
    /// Where the program header table sits in the file.
    e_phoff: u64,
    e_shoff: u64,
    e_flags: u32,
    e_ehsize: u16,
    /// The size of one program header entry.
    e_phentsize: u16,
    /// The number of program header entries.
    e_phnum: u16,
    e_shentsize: u16,
    e_shnum: u16,
    e_shstrndx: u16,
}

/// One 56 byte program header entry.
#[repr(C)]
#[derive(Clone, Copy)]
struct Elf64Phdr {
    /// `PT_LOAD` for the entries the loader copies.
    p_type: u32,
    p_flags: u32,
    /// Where the bytes start in the file.
    p_offset: u64,
    /// Where the bytes start in guest memory.
    p_vaddr: u64,
    p_paddr: u64,
    /// How many bytes the file holds for this segment.
    p_filesz: u64,
    /// How many bytes the segment occupies in guest memory.
    p_memsz: u64,
    p_align: u64,
}

/// What the loader learned about an image before it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Image {
    /// The address the entry point starts at.
    pub entry: u64,
    /// The highest guest physical byte the image reaches, rounded up to a page.
    pub last_byte: u64,
}

/// One segment the loader copied, and what it copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadedSegment {
    /// The guest physical address the segment starts at.
    pub paddr: u64,
    /// The bytes the segment occupies in guest memory.
    pub memsz: u64,
}

/// Read the image at `path` and copy every `PT_LOAD` segment into `guest`.
///
/// The bytes past `p_filesz` in a segment are zeroed, because a file holds no
/// `.bss` and the loader owns the whole of guest memory.
pub fn load(path: &Path, guest: &mut [u8]) -> Result<(Image, Vec<LoadedSegment>), String> {
    let bytes = fs::read(path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    let image = parse(&bytes)?;
    let mut segments = Vec::new();
    let mut last = 0u64;
    for index in 0..image.header.e_phnum {
        let entry = segment_at(&bytes, &image.header, index)?;
        if entry.p_type != PT_LOAD {
            continue;
        }
        copy_segment(&bytes, &entry, guest)?;
        let end = checked_end(&entry)?;
        last = last.max(end);
        segments.push(LoadedSegment {
            paddr: entry.p_vaddr,
            memsz: entry.p_memsz,
        });
    }
    if segments.is_empty() {
        return Err(format!(
            "{} holds no loadable segment, so nothing runs",
            path.display()
        ));
    }
    Ok((
        Image {
            entry: image.header.e_entry,
            last_byte: last,
        },
        segments,
    ))
}

/// The parsed header, checked against the one shape the loader supports.
struct Parsed {
    header: Elf64Header,
}

fn parse(bytes: &[u8]) -> Result<Parsed, String> {
    if bytes.len() < 64 {
        return Err(format!(
            "the image is {} bytes, and a 64-bit ELF header alone is 64",
            bytes.len()
        ));
    }
    let header = unsafe { read_struct::<Elf64Header>(bytes, 0)? };
    if header.ident[0..4] != ELF_MAGIC {
        return Err("the image is not an ELF file".to_string());
    }
    if header.ident[4] != ELFCLASS64 {
        return Err("the image is not a 64-bit ELF file".to_string());
    }
    if header.ident[5] != ELFDATA2LSB {
        return Err("the image is not a little endian ELF file".to_string());
    }
    if header.e_machine != EM_X86_64 {
        return Err(format!(
            "the image names machine 0x{:x}, and x86-64 is 0x{:x}",
            header.e_machine, EM_X86_64
        ));
    }
    if !is_valid(header.e_entry) {
        return Err(format!(
            "the entry point 0x{:x} is not an address the loader maps",
            header.e_entry
        ));
    }
    let table_bytes = table_bytes(&header)?;
    if table_bytes > bytes.len() as u64 {
        return Err(format!(
            "the program header table is {table_bytes} bytes, and the file is {}",
            bytes.len()
        ));
    }
    Ok(Parsed { header })
}

/// The program header entry at `index`, read where the header table says.
fn segment_at(bytes: &[u8], header: &Elf64Header, index: u16) -> Result<Elf64Phdr, String> {
    let entry_size = u64::from(header.e_phentsize);
    if entry_size < 56 {
        return Err(format!(
            "one program header is {entry_size} bytes, and a 64-bit one is 56"
        ));
    }
    let at = header.e_phoff + u64::from(index) * entry_size;
    // SAFETY: the slice bounds are checked in `parse`, which holds the whole
    // file, and the entry size is at least 56.
    unsafe { read_struct::<Elf64Phdr>(bytes, at) }
}

/// Copy one segment and zero the tail the file does not hold.
fn copy_segment(bytes: &[u8], entry: &Elf64Phdr, guest: &mut [u8]) -> Result<(), String> {
    let start = entry.p_vaddr;
    let end = checked_end(entry)?;
    let span = end - start;
    let size = usize::try_from(span)
        .map_err(|_| format!("a segment of {span} bytes does not fit this machine"))?;
    let from = usize::try_from(start).map_err(|_| {
        format!(
            "the segment starts at 0x{:x}, which is past the guest memory",
            start
        )
    })?;
    if from + size > guest.len() {
        return Err(format!(
            "the segment ends at 0x{end:x}, and the guest memory is 0x{:x} bytes",
            guest.len()
        ));
    }
    let file_bytes = usize::try_from(entry.p_filesz).map_err(|_| {
        format!(
            "the segment holds 0x{:x} file bytes, which do not fit this machine",
            entry.p_filesz
        )
    })?;
    let file_at = usize::try_from(entry.p_offset).map_err(|_| {
        format!(
            "the segment starts at file offset 0x{:x}, which is past the end of the file",
            entry.p_offset
        )
    })?;
    if file_at + file_bytes > bytes.len() {
        return Err(format!(
            "the segment reads {} bytes from offset {}, and the file is {} bytes",
            file_bytes,
            file_at,
            bytes.len()
        ));
    }
    guest[from..from + size].fill(0);
    guest[from..from + file_bytes].copy_from_slice(&bytes[file_at..file_at + file_bytes]);
    Ok(())
}

/// The last guest byte a segment reaches, checked to be above its start.
fn checked_end(entry: &Elf64Phdr) -> Result<u64, String> {
    let end = entry.p_vaddr.checked_add(entry.p_memsz).ok_or_else(|| {
        format!(
            "the segment at 0x{:x} overflows a 64-bit address",
            entry.p_vaddr
        )
    })?;
    if entry.p_memsz < entry.p_filesz {
        return Err(format!(
            "the segment at 0x{:x} holds more file bytes than it occupies",
            entry.p_vaddr
        ));
    }
    Ok(end)
}

/// The bytes the whole program header table occupies.
fn table_bytes(header: &Elf64Header) -> Result<u64, String> {
    header
        .e_phoff
        .checked_add(u64::from(header.e_phentsize) * u64::from(header.e_phnum))
        .ok_or_else(|| "the program header table address overflows".to_string())
}

/// True for an address the loader can map.
///
/// The loader puts its identity page tables below [`crate::machine::PAGE_TABLE_BYTES`],
/// and the driver links every image above that area, so an entry point below it
/// names a shape no Flint image has.
fn is_valid(address: u64) -> bool {
    address >= crate::machine::PAGE_TABLE_BYTES
}

/// Read a `#pragma packed`-style struct out of a byte slice.
///
/// # Safety
/// `bytes` holds at least `size_of::<T>()` bytes from `at`, which the caller
/// proves before calling. The struct is `#[repr(C)]`, so the read is a plain
/// load with no padding to invent.
unsafe fn read_struct<T: Copy>(bytes: &[u8], at: u64) -> Result<T, String> {
    let at = usize::try_from(at)
        .map_err(|_| format!("the offset {at} is past what this machine can address"))?;
    if at + std::mem::size_of::<T>() > bytes.len() {
        return Err(format!(
            "the offset {at} is past the {} bytes the file holds",
            bytes.len()
        ));
    }
    Ok(unsafe { (bytes.as_ptr().add(at) as *const T).read_unaligned() })
}
