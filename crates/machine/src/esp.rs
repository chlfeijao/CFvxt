//! Transaction log and memory image for the ESP DSP host port.
//!
//! The DSP is reached through a byte-wide command/status register and a 2048-slot data window.
//! This model reconstructs the host-port transactions the firmware performs and keeps the last
//! value written to each (command, slot) pair. It only observes accesses: the board still stores
//! and returns every byte exactly as before, so emulation is unchanged.
//!
//! Physical layout:
//! * `0x1000_0000..0x1000_2000`: data window. Slot `idx` occupies the four byte lanes at
//!   `0x1000_0000 + 4 * idx`; lane 3 completes a transaction.
//! * `0x1000_2000..0x1000_2006`: byte registers. `0x1000_2003` is the command register.
//! * XT only, area 1: `0x0400_0000..0x0402_0000` audio DMA windows (byte counts only) and
//!   `0x0402_0000..0x0404_0000` control windows (writes go to the log).

use std::collections::BTreeMap;
use std::io::{self, BufWriter, Write};
use std::path::Path;

/// Physical range of the host port that the board forwards to this model.
pub const HOST_RANGE: core::ops::Range<u32> = 0x1000_0000..0x1000_3000;
/// Physical start of the data window (slot 0).
const DATA_BASE: u32 = 0x1000_0000;
/// End (exclusive) of the data window.
const DATA_END: u32 = 0x1000_2000;
/// Byte registers that follow the data window.
const REG_RANGE: core::ops::Range<u32> = 0x1000_2000..0x1000_2006;
/// Command/status register: the host writes a command byte here.
pub const CMD_ADDR: u32 = 0x1000_2003;
/// Area-1 audio DMA windows (XT only). Counted, not logged.
pub const AUDIO_RANGE: core::ops::Range<u32> = 0x0400_0000..0x0402_0000;
/// Area-1 control windows (XT only). Writes are logged.
pub const CTRL_RANGE: core::ops::Range<u32> = 0x0402_0000..0x0404_0000;
/// Area-1 range forwarded to this model on the XT.
pub const AREA1_RANGE: core::ops::Range<u32> = 0x0400_0000..0x0404_0000;

/// Default number of entries kept in the in-memory log.
pub const DEFAULT_LOG_LIMIT: usize = 2_000_000;

/// Direction of a host-port access.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    /// The host wrote the access.
    Write,
    /// The host read the access.
    Read,
}

/// One host-port transaction: the four lanes of a slot, completed by the lane-3 access.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Txn {
    /// Machine step of the completing access.
    pub step: u64,
    /// PC of the instruction that made the access.
    pub pc: u32,
    /// Last command byte written to `CMD_ADDR` (0 if none yet).
    pub cmd: u8,
    /// Slot index, `0..2048`.
    pub idx: u16,
    /// Lanes 0..3, little-endian: lane 0 is bits 7..0.
    pub data: u32,
    /// Direction of the access.
    pub kind: Kind,
}

/// A write to a byte register or an area-1 control window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RegWrite {
    /// Machine step of the write.
    pub step: u64,
    /// PC of the instruction that made the write.
    pub pc: u32,
    /// Physical address.
    pub addr: u32,
    /// Access size in bytes.
    pub size: u8,
    /// Value written.
    pub value: u32,
}

/// One log entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Entry {
    /// A host-port transaction.
    Txn(Txn),
    /// A register-level write.
    Reg(RegWrite),
}

/// Transactions seen for one command byte.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CmdCount {
    /// Write transactions.
    pub writes: u64,
    /// Read transactions.
    pub reads: u64,
}

/// The ESP host-port model, owned by [`crate::Board`].
///
/// Logging is off by default; while it is off the model stores nothing. The log and the drop
/// counter are transient and are not part of a snapshot (see the `Board::esp` field).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Esp {
    /// Record transactions, registers and the memory image.
    #[serde(default)]
    pub log_enabled: bool,
    /// Maximum number of entries kept in `log`; later entries only increase `log_dropped`.
    #[serde(default = "default_log_limit")]
    pub log_limit: usize,
    /// Transactions and register writes, oldest first.
    #[serde(skip)]
    pub log: Vec<Entry>,
    /// Entries not stored because `log_limit` was reached.
    #[serde(skip)]
    pub log_dropped: u64,
    /// Last command byte written to `CMD_ADDR`.
    #[serde(default)]
    pub cmd: Option<u8>,
    /// Slot whose lanes are being gathered, with the lanes seen so far.
    #[serde(default)]
    pending: Option<(u16, u32)>,
    /// Last value written per `(command, slot)`. Command 0 means "before any command".
    #[serde(default)]
    pub image: BTreeMap<(u8, u16), u32>,
    /// Transactions per command byte.
    #[serde(default)]
    pub counts: BTreeMap<u8, CmdCount>,
    /// Register-level writes seen (byte registers and control windows).
    #[serde(default)]
    pub reg_writes: u64,
    /// Bytes moved through the area-1 audio windows (XT).
    #[serde(default)]
    pub audio_bytes: u64,
}

const fn default_log_limit() -> usize {
    DEFAULT_LOG_LIMIT
}

impl Default for Esp {
    fn default() -> Self {
        Self {
            log_enabled: false,
            log_limit: DEFAULT_LOG_LIMIT,
            log: Vec::new(),
            log_dropped: 0,
            cmd: None,
            pending: None,
            image: BTreeMap::new(),
            counts: BTreeMap::new(),
            reg_writes: 0,
            audio_bytes: 0,
        }
    }
}

impl Esp {
    /// Observe an access of `size` bytes at physical `addr`. `value` is the value written, or the
    /// value the read returned (little-endian: byte `i` is bits `8i..8i+7`).
    ///
    /// The caller forwards only host-port and (on the XT) area-1 addresses, and only while
    /// `log_enabled` is set.
    pub fn observe(&mut self, step: u64, pc: u32, addr: u32, size: u8, value: u32, kind: Kind) {
        if !self.log_enabled {
            return;
        }
        if HOST_RANGE.contains(&addr) && addr < DATA_END {
            for i in 0..u32::from(size) {
                self.lane(step, pc, addr + i, (value >> (8 * i)) as u8, kind);
            }
        } else if REG_RANGE.contains(&addr) {
            if kind == Kind::Write {
                for i in 0..u32::from(size) {
                    if addr + i == CMD_ADDR {
                        self.cmd = Some((value >> (8 * i)) as u8);
                        self.pending = None;
                    }
                }
                self.reg_write(step, pc, addr, size, value);
            }
        } else if AUDIO_RANGE.contains(&addr) {
            self.audio_bytes += u64::from(size);
        } else if CTRL_RANGE.contains(&addr) && kind == Kind::Write {
            self.reg_write(step, pc, addr, size, value);
        }
    }

    /// Accumulate one data-window lane; the lane-3 access completes the transaction.
    fn lane(&mut self, step: u64, pc: u32, addr: u32, byte: u8, kind: Kind) {
        let idx = ((addr - DATA_BASE) / 4) as u16;
        let lane = addr & 3;
        let mut data = match self.pending {
            Some((p, d)) if p == idx => d,
            _ => 0,
        };
        data |= u32::from(byte) << (8 * lane);
        if lane != 3 {
            self.pending = Some((idx, data));
            return;
        }
        self.pending = None;
        let cmd = self.cmd.unwrap_or(0);
        let count = self.counts.entry(cmd).or_default();
        match kind {
            Kind::Write => {
                count.writes += 1;
                self.image.insert((cmd, idx), data);
            }
            Kind::Read => count.reads += 1,
        }
        self.push(Entry::Txn(Txn { step, pc, cmd, idx, data, kind }));
    }

    fn reg_write(&mut self, step: u64, pc: u32, addr: u32, size: u8, value: u32) {
        self.reg_writes += 1;
        self.push(Entry::Reg(RegWrite { step, pc, addr, size, value }));
    }

    fn push(&mut self, entry: Entry) {
        if self.log.len() < self.log_limit {
            self.log.push(entry);
        } else {
            self.log_dropped += 1;
        }
    }

    /// Number of distinct slots whose last write used command `cmd`.
    #[must_use]
    pub fn distinct_slots(&self, cmd: u8) -> usize {
        self.image.range((cmd, 0)..=(cmd, u16::MAX)).count()
    }

    /// Write the log as text, one entry per line.
    ///
    /// # Errors
    /// Fails if the file cannot be created or written.
    pub fn write_log(&self, path: &Path) -> io::Result<()> {
        let mut out = BufWriter::new(std::fs::File::create(path)?);
        for entry in &self.log {
            match entry {
                Entry::Txn(t) => {
                    let rw = if t.kind == Kind::Write { 'W' } else { 'R' };
                    writeln!(
                        out,
                        "S={} PC={:08x} {rw} cmd={:02x} idx={:04x} data={:08x}",
                        t.step, t.pc, t.cmd, t.idx, t.data
                    )?;
                }
                Entry::Reg(r) => writeln!(
                    out,
                    "S={} PC={:08x} REG addr={:08x} size={} val={:x}",
                    r.step, r.pc, r.addr, r.size, r.value
                )?,
            }
        }
        out.flush()
    }

    /// Write the memory image as text: a `#` header with the per-command counters, then one
    /// `cmd=CC idx=IIII val=VVVVVVVV` line per written slot, sorted by command then slot.
    ///
    /// # Errors
    /// Fails if the file cannot be created or written.
    pub fn write_image(&self, path: &Path) -> io::Result<()> {
        let mut out = BufWriter::new(std::fs::File::create(path)?);
        writeln!(out, "# ESP host-port memory image: last value written per (command, slot)")?;
        writeln!(out, "# logged entries {} (dropped {})", self.log.len(), self.log_dropped)?;
        writeln!(out, "# register writes {}, audio window bytes {}", self.reg_writes, self.audio_bytes)?;
        for (cmd, c) in &self.counts {
            writeln!(
                out,
                "# cmd={cmd:02x} writes={} reads={} distinct_slots={}",
                c.writes,
                c.reads,
                self.distinct_slots(*cmd)
            )?;
        }
        for (&(cmd, idx), &val) in &self.image {
            writeln!(out, "cmd={cmd:02x} idx={idx:04x} val={val:08x}")?;
        }
        out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Board, Model};
    use sh4::Bus;

    fn board(model: Model) -> Board {
        let mut b = Board::new(vec![0xFF; 0x1000], model, None);
        b.log_new_io = false;
        b.esp.log_enabled = true;
        b
    }

    fn txns(b: &Board) -> Vec<Txn> {
        b.esp
            .log
            .iter()
            .filter_map(|e| match e {
                Entry::Txn(t) => Some(*t),
                Entry::Reg(_) => None,
            })
            .collect()
    }

    fn put_slot(b: &mut Board, idx: u32, v: u32) {
        for lane in 0..4 {
            b.write8(DATA_BASE + idx * 4 + lane, (v >> (8 * lane)) as u8);
        }
    }

    #[test]
    fn write_command_to_slot_five_is_one_transaction_and_reads_back() {
        let mut b = board(Model::VSynth);
        b.step = 7;
        b.pc = 0xA000_1234;
        b.write8(CMD_ADDR, 0x34);
        put_slot(&mut b, 5, 0x89ab_cdef);
        let t = txns(&b);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0], Txn { step: 7, pc: 0xA000_1234, cmd: 0x34, idx: 5, data: 0x89ab_cdef, kind: Kind::Write });
        assert_eq!(b.esp.image.get(&(0x34, 5)), Some(&0x89ab_cdef));
        assert_eq!(b.esp.counts.get(&0x34).map(|c| c.writes), Some(1));
        // The DSP keeps the word: a read-select of slot 5 latches it into the mailbox, which every
        // host read of the data window returns.
        b.write8(CMD_ADDR, 0x37);
        put_slot(&mut b, 5, 0);
        // Program words below slot 1024 keep 24 bits.
        assert_eq!(b.read32(DATA_BASE), 0x00ab_cdef);
        assert_eq!(b.read8(DATA_BASE + 1), 0xcd);
    }

    #[test]
    fn read_command_yields_read_transaction_with_stored_value() {
        let mut b = board(Model::VSynth);
        b.write8(CMD_ADDR, 0x34);
        put_slot(&mut b, 9, 0x0102_0304);
        b.write8(CMD_ADDR, 0x37);
        put_slot(&mut b, 9, 0);
        let mut got = 0;
        for lane in 0..4 {
            got |= u32::from(b.read8(DATA_BASE + lane)) << (8 * lane);
        }
        assert_eq!(got, 0x0002_0304, "24-bit program word");
        let t = txns(&b);
        let last = t.last().expect("read transaction");
        assert_eq!((last.kind, last.idx, last.cmd, last.data), (Kind::Read, 0, 0x37, 0x0002_0304));
        assert_eq!(b.esp.counts.get(&0x37).map(|c| c.reads), Some(1));
    }

    #[test]
    fn byte_registers_are_logged_and_status_still_reads_zero() {
        let mut b = board(Model::VSynth);
        b.write8(0x1000_2000, 0xFB);
        b.write8(CMD_ADDR, 0x35);
        assert_eq!(b.read8(CMD_ADDR), 0, "mailbox byte 3 is zero before any read-select");
        assert_eq!(b.read8(0x1000_2000), 0, "byte registers are write-only in the model");
        let regs: Vec<RegWrite> = b
            .esp
            .log
            .iter()
            .filter_map(|e| match e {
                Entry::Reg(r) => Some(*r),
                Entry::Txn(_) => None,
            })
            .collect();
        assert_eq!(regs.len(), 2);
        assert_eq!((regs[0].addr, regs[0].size, regs[0].value), (0x1000_2000, 1, 0xFB));
        assert_eq!(b.esp.reg_writes, 2);
    }

    #[test]
    fn xt_control_window_writes_are_logged_and_audio_is_only_counted() {
        let mut b = board(Model::VSynthXt);
        b.write32(0x0402_0010, 0x1234_5678);
        b.write8(0x0400_0000, 0x55);
        b.write8(0x0401_0000, 0x66);
        assert_eq!(b.esp.audio_bytes, 2);
        assert!(b.esp.log.iter().any(|e| matches!(e, Entry::Reg(r) if r.addr == 0x0402_0010 && r.value == 0x1234_5678)));
        assert_eq!(b.esp.log.len(), 1, "audio windows must not enter the log");
    }

    #[test]
    fn vsynth_does_not_observe_area_one() {
        let mut b = board(Model::VSynth);
        b.write32(0x0402_0010, 1);
        assert!(b.esp.log.is_empty());
        assert_eq!(b.esp.audio_bytes, 0);
    }

    #[test]
    fn disabled_logging_stores_nothing_and_io_values_are_unchanged() {
        let mut b = board(Model::VSynth);
        b.esp.log_enabled = false;
        b.write8(CMD_ADDR, 0x34);
        put_slot(&mut b, 3, 0xDEAD_BEEF);
        assert!(b.esp.log.is_empty());
        assert!(b.esp.image.is_empty());
        assert!(b.esp.counts.is_empty());
        assert_eq!(b.esp.log_dropped, 0);
    }

    #[test]
    fn log_limit_counts_overflow() {
        let mut b = board(Model::VSynth);
        b.esp.log_limit = 2;
        put_slot(&mut b, 0, 1);
        put_slot(&mut b, 1, 2);
        put_slot(&mut b, 2, 3);
        assert_eq!(b.esp.log.len(), 2);
        assert_eq!(b.esp.log_dropped, 1);
        assert_eq!(b.esp.image.len(), 3, "the memory image is not limited");
    }

    #[test]
    fn serde_round_trip_keeps_model_state() {
        let mut b = board(Model::VSynth);
        b.write8(CMD_ADDR, 0x34);
        put_slot(&mut b, 4, 0xCAFE_F00D);
        let bytes = bincode::serde::encode_to_vec(&b.esp, bincode::config::standard()).expect("encode");
        let (back, _): (Esp, usize) =
            bincode::serde::decode_from_slice(&bytes, bincode::config::standard()).expect("decode");
        assert_eq!(back.image, b.esp.image);
        assert_eq!(back.counts, b.esp.counts);
        assert_eq!(back.cmd, b.esp.cmd);
        assert!(back.log.is_empty(), "the log is transient");
    }

    #[test]
    fn write_log_and_image_produce_text() {
        let mut b = board(Model::VSynth);
        b.step = 42;
        b.pc = 0xA000_0010;
        b.write8(CMD_ADDR, 0x34);
        put_slot(&mut b, 0x123, 0x89ab_cdef);
        let dir = std::env::temp_dir().join(format!("esp-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let log = dir.join("log.txt");
        let img = dir.join("img.txt");
        b.esp.write_log(&log).expect("log");
        b.esp.write_image(&img).expect("image");
        let text = std::fs::read_to_string(&log).expect("read log");
        assert!(text.contains("S=42 PC=a0000010 W cmd=34 idx=0123 data=89abcdef"), "{text}");
        let image = std::fs::read_to_string(&img).expect("read image");
        assert!(image.contains("cmd=34 idx=0123 val=89abcdef"), "{image}");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }
}
