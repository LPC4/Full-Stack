pub const INTEGER_REGISTER_NAMES: [&str; 32] = [
    "zero", "ra", "sp", "gp", "tp", "t0", "t1", "t2", "s0", "s1", "a0", "a1", "a2", "a3", "a4",
    "a5", "a6", "a7", "s2", "s3", "s4", "s5", "s6", "s7", "s8", "s9", "s10", "s11", "t3", "t4",
    "t5", "t6",
];

pub const FLOAT_REGISTER_NAMES: [&str; 32] = [
    "ft0", "ft1", "ft2", "ft3", "ft4", "ft5", "ft6", "ft7", "fs0", "fs1", "fa0", "fa1", "fa2",
    "fa3", "fa4", "fa5", "fa6", "fa7", "fs2", "fs3", "fs4", "fs5", "fs6", "fs7", "fs8", "fs9",
    "fs10", "fs11", "ft8", "ft9", "ft10", "ft11",
];

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct IntReg(pub(super) u8);

impl IntReg {
    pub const fn new(number: u8) -> Option<Self> {
        if number < 32 {
            Some(Self(number))
        } else {
            None
        }
    }

    pub const fn number(self) -> u8 {
        self.0
    }

    pub fn abi_name(self) -> &'static str {
        INTEGER_REGISTER_NAMES[usize::from(self.0)]
    }

    pub fn parse(name: &str) -> Option<Self> {
        let name = name.trim();
        if name == "fp" {
            return Some(Self(8));
        }
        let number = parse_numbered_register(name, 'x').or_else(|| {
            INTEGER_REGISTER_NAMES
                .iter()
                .position(|candidate| *candidate == name)
        })?;
        Some(Self(number as u8))
    }
}

impl From<IntReg> for u8 {
    fn from(register: IntReg) -> Self {
        register.number()
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FpReg(pub(super) u8);

impl FpReg {
    pub const fn new(number: u8) -> Option<Self> {
        if number < 32 {
            Some(Self(number))
        } else {
            None
        }
    }

    pub const fn number(self) -> u8 {
        self.0
    }

    pub fn abi_name(self) -> &'static str {
        FLOAT_REGISTER_NAMES[usize::from(self.0)]
    }

    pub fn parse(name: &str) -> Option<Self> {
        let name = name.trim();
        let number = parse_numbered_register(name, 'f').or_else(|| {
            FLOAT_REGISTER_NAMES
                .iter()
                .position(|candidate| *candidate == name)
        })?;
        Some(Self(number as u8))
    }
}

impl From<FpReg> for u8 {
    fn from(register: FpReg) -> Self {
        register.number()
    }
}

pub fn integer_register_name(register: usize) -> Option<&'static str> {
    INTEGER_REGISTER_NAMES.get(register).copied()
}

pub fn float_register_name(register: usize) -> Option<&'static str> {
    FLOAT_REGISTER_NAMES.get(register).copied()
}

/// Named control and status registers, with their 12-bit addresses.
const CSR_ADDRESSES: &[(&str, u16)] = &[
    // Machine mode
    ("mstatus", 0x300),
    ("misa", 0x301),
    ("medeleg", 0x302),
    ("mideleg", 0x303),
    ("mie", 0x304),
    ("mtvec", 0x305),
    ("mscratch", 0x340),
    ("mepc", 0x341),
    ("mcause", 0x342),
    ("mtval", 0x343),
    ("mip", 0x344),
    ("pmpcfg0", 0x3A0),
    ("pmpaddr0", 0x3B0),
    // Supervisor mode
    ("sstatus", 0x100),
    ("sie", 0x104),
    ("stvec", 0x105),
    ("sscratch", 0x140),
    ("sepc", 0x141),
    ("scause", 0x142),
    ("stval", 0x143),
    ("sip", 0x144),
    ("satp", 0x180),
];

/// The address of a control and status register such as `sstatus`.
pub fn csr_address(name: &str) -> Option<u16> {
    CSR_ADDRESSES
        .iter()
        .find_map(|&(candidate, address)| (candidate == name).then_some(address))
}

pub fn is_register_name(name: &str) -> bool {
    IntReg::parse(name).is_some() || FpReg::parse(name).is_some()
}

fn parse_numbered_register(name: &str, prefix: char) -> Option<usize> {
    let number = name.strip_prefix(prefix)?.parse::<usize>().ok()?;
    (number < 32).then_some(number)
}
