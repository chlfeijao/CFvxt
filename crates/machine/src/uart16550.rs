//! 16550-compatible UART on the V-Synth XT board, area 4 at `0x1100_0000..0x1100_0008`.
//!
//! The chip has eight byte registers at stride 1 (address bits 2..0), and the firmware drives it
//! the way a 16550 driver does: DLAB divisor latch, IER, FCR, LCR, MCR and LSR, with the
//! interrupt output on the IRQ2 pin (INTEVT 0x300, see [`crate::board`]).
//!
//! Model:
//!
//! * Transmit: a holding register (one byte, or a 16-byte FIFO when FCR enables it) feeds a
//!   shift register. A byte moves from the holding register to the shifter as soon as the shifter
//!   is free; THRE is set while the holding register is empty. A character takes its frame time
//!   (`start + data + parity + stop` bits at `16 * divisor` UART clocks per bit) and is logged in
//!   [`Uart16550::tx_log`] when it has been shifted out. In loopback (MCR LOOP) it is received
//!   instead.
//! * Receive: [`Uart16550::rx_push`] puts bytes on the line, and they arrive one character time
//!   apart, as a stream at the baud rate would. Overflow sets OE, a 16-byte FIFO keeps its data
//!   and drops the new byte, and a 16450-style single register is overwritten. With the FIFO on, a
//!   character timeout fires after four character times without a read while data is waiting
//!   below the trigger level.
//! * Interrupts, in IIR priority order: receiver line status (OE, enabled by IER bit 2), received
//!   data at the trigger level, character timeout, and THRE. THRE latches when the holding
//!   register empties or when IER bit 1 is set while it is empty; reading IIR while THRE is the
//!   reported source, or writing THR, clears the latch. The INT output is gated by MCR OUT2 and
//!   forced off in loopback. The board raises IRQ2 from [`Uart16550::irq_line`].
//! * Timing: the UART clock is [`UART_CLOCK_HZ`]. It is inferred from the firmware's divisor
//!   write (DLL = 12, DLM = 0) and 16x oversampling, which gives the MIDI rate of 31,250 baud
//!   exactly. Shifter completions are the only time-based events and go through
//!   [`Uart16550::cycles_to_event`] and [`Uart16550::tick`], so the machine's event cap and idle
//!   skipping see them like the on-chip timers.
//!
//! Not modelled: modem-status deltas (MSR reads the loopback lines only), parity and framing
//! errors on received data, and the DMA mode pins.

use std::collections::VecDeque;

use crate::dsp::CPU_HZ;

/// Physical base of the UART registers (area 4, XT only).
pub const UART_BASE: u32 = 0x1100_0000;
/// Size of the register window in bytes. Address bits above 2..0 are not decoded.
pub const UART_WINDOW: u32 = 8;
/// UART input clock in Hz. Inferred from the firmware's divisor (see the module documentation).
pub const UART_CLOCK_HZ: u64 = 6_000_000;
/// CPU cycles per UART clock (`CPU_HZ / UART_CLOCK_HZ`, 40 at 240 MHz and 6 MHz).
pub const CYCLES_PER_UART_CLOCK: u64 = CPU_HZ / UART_CLOCK_HZ;
const _: () = assert!(
    CPU_HZ.is_multiple_of(UART_CLOCK_HZ),
    "the UART clock must divide the CPU clock"
);

/// FIFO depth in bytes, on each of the transmit and receive sides.
pub const FIFO_DEPTH: usize = 16;
/// Character times without a receive read before the timeout fires (16550: four).
const TIMEOUT_CHARS: u64 = 4;
/// Most transmitted bytes kept in [`Uart16550::tx_log`].
pub const TX_LOG_LIMIT: usize = 1 << 16;

const REG_DATA: u32 = 0;
const REG_IER: u32 = 1;
const REG_IIR_FCR: u32 = 2;
const REG_LCR: u32 = 3;
const REG_MCR: u32 = 4;
const REG_LSR: u32 = 5;
const REG_MSR: u32 = 6;

const IER_RDA: u8 = 0x01;
const IER_THRE: u8 = 0x02;
const IER_RLS: u8 = 0x04;

const FCR_ENABLE: u8 = 0x01;
const FCR_RX_RESET: u8 = 0x02;
const FCR_TX_RESET: u8 = 0x04;

const LCR_PARITY: u8 = 0x08;
const LCR_STOP2: u8 = 0x04;
const LCR_DLAB: u8 = 0x80;

const MCR_LOOP: u8 = 0x10;
const MCR_OUT2: u8 = 0x08;
const MCR_MASK: u8 = 0x1F;

const LSR_DR: u8 = 0x01;
const LSR_OE: u8 = 0x02;
const LSR_THRE: u8 = 0x20;
const LSR_TEMT: u8 = 0x40;

const IIR_NONE: u8 = 0x01;
const IIR_RLS: u8 = 0x06;
const IIR_RDA: u8 = 0x04;
const IIR_TIMEOUT: u8 = 0x0C;
const IIR_THRE: u8 = 0x02;
/// IIR bits 7:6 when the FIFO is enabled.
const IIR_FIFO: u8 = 0xC0;

/// Counters for diagnostics. They are part of the snapshot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UartStats {
    /// Characters shifted out.
    pub tx_bytes: u64,
    /// Holding-register writes that replaced a byte still waiting for the shifter.
    pub tx_overwrites: u64,
    /// Characters received (injected).
    pub rx_bytes: u64,
    /// Received characters lost to overrun.
    pub rx_overruns: u64,
    /// Writes to DLL or DLM.
    pub divisor_writes: u64,
}

/// The 16550 register file and its transmit and receive engines.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent FIFO and interrupt flags, not a state machine"
)]
pub struct Uart16550 {
    dll: u8,
    dlm: u8,
    ier: u8,
    lcr: u8,
    mcr: u8,
    scr: u8,
    fifo_enabled: bool,
    /// FCR bits 7:6 (receive trigger select), kept while the FIFO is enabled.
    trigger_sel: u8,
    /// Received characters not yet read.
    rx: VecDeque<u8>,
    /// Overrun flag (LSR OE), cleared by reading LSR.
    overrun: bool,
    /// CPU cycles until the character timeout fires, while armed.
    rx_timeout: Option<u64>,
    /// The character timeout fired and no receive read has cleared it.
    timeout_pending: bool,
    /// Bytes on the receive line that have not arrived yet.
    wire: VecDeque<u8>,
    /// CPU cycles until the next line byte arrives, while `wire` is not empty.
    wire_left: Option<u64>,
    /// Holding register contents: bytes waiting for the shifter.
    tx: VecDeque<u8>,
    /// Byte in the shift register.
    tsr: Option<u8>,
    /// CPU cycles left in the character in the shift register.
    tx_left: u64,
    /// THRE interrupt latch.
    thre_pending: bool,
    /// Bytes shifted out (loopback bytes excluded), in order, up to [`TX_LOG_LIMIT`].
    pub tx_log: Vec<u8>,
    /// Counters.
    pub stats: UartStats,
}

impl Default for Uart16550 {
    fn default() -> Self {
        Self::new()
    }
}

impl Uart16550 {
    /// The chip after reset: registers zero, transmitter and receiver empty, THRE and TEMT set.
    #[must_use]
    pub fn new() -> Self {
        Self {
            dll: 0,
            dlm: 0,
            ier: 0,
            lcr: 0,
            mcr: 0,
            scr: 0,
            fifo_enabled: false,
            trigger_sel: 0,
            rx: VecDeque::new(),
            overrun: false,
            rx_timeout: None,
            timeout_pending: false,
            wire: VecDeque::new(),
            wire_left: None,
            tx: VecDeque::new(),
            tsr: None,
            tx_left: 0,
            thre_pending: false,
            tx_log: Vec::new(),
            stats: UartStats::default(),
        }
    }

    /// The 16-bit baud divisor from DLM:DLL. A zero divisor is treated as 1.
    #[must_use]
    pub fn divisor(&self) -> u16 {
        u16::from_le_bytes([self.dll, self.dlm])
    }

    /// Baud rate at the current divisor (16x oversampling).
    #[must_use]
    pub fn baud(&self) -> u64 {
        UART_CLOCK_HZ / (16 * u64::from(self.divisor().max(1)))
    }

    /// The line control register value.
    #[must_use]
    pub fn lcr(&self) -> u8 {
        self.lcr
    }

    /// The interrupt enable register value.
    #[must_use]
    pub fn ier(&self) -> u8 {
        self.ier
    }

    /// The modem control register value.
    #[must_use]
    pub fn mcr(&self) -> u8 {
        self.mcr
    }

    /// Whether the FIFOs are enabled (FCR bit 0).
    #[must_use]
    pub fn fifo_enabled(&self) -> bool {
        self.fifo_enabled
    }

    /// CPU cycles of one bit time at the current divisor.
    fn bit_cycles(&self) -> u64 {
        16 * u64::from(self.divisor().max(1)) * CYCLES_PER_UART_CLOCK
    }

    /// CPU cycles of one character frame at the current LCR and divisor: start bit, word, parity,
    /// and 1, 1.5 or 2 stop bits.
    #[must_use]
    pub fn char_cycles(&self) -> u64 {
        let word = u64::from((self.lcr & 3) + 5);
        let parity = u64::from(self.lcr & LCR_PARITY != 0);
        // Stop bits in half-bit units: 1 -> 2, 1.5 (5-bit word) -> 3, 2 -> 4.
        let stop_halves = if self.lcr & LCR_STOP2 == 0 {
            2
        } else if word == 5 {
            3
        } else {
            4
        };
        // The bit time is even, so the halves divide exactly.
        self.bit_cycles() * (2 * (1 + word + parity) + stop_halves) / 2
    }

    /// The receive trigger level in characters: 1 without the FIFO, else FCR bits 7:6 selecting
    /// 1, 4, 8 or 14.
    fn rx_trigger(&self) -> usize {
        if self.fifo_enabled {
            [1, 4, 8, 14][usize::from(self.trigger_sel & 3)]
        } else {
            1
        }
    }

    fn rx_capacity(&self) -> usize {
        if self.fifo_enabled { FIFO_DEPTH } else { 1 }
    }

    fn tx_capacity(&self) -> usize {
        if self.fifo_enabled { FIFO_DEPTH } else { 1 }
    }

    fn dlab(&self) -> bool {
        self.lcr & LCR_DLAB != 0
    }

    /// The transmit holding register is empty.
    fn thre(&self) -> bool {
        self.tx.is_empty()
    }

    /// Both the holding register and the shifter are empty.
    fn temt(&self) -> bool {
        self.tx.is_empty() && self.tsr.is_none()
    }

    /// Highest-priority pending interrupt as its IIR identification bits, if any.
    fn pending_id(&self) -> Option<u8> {
        if self.ier & IER_RLS != 0 && self.overrun {
            return Some(IIR_RLS);
        }
        if self.ier & IER_RDA != 0 && self.rx.len() >= self.rx_trigger() {
            return Some(IIR_RDA);
        }
        if self.ier & IER_RDA != 0 && self.timeout_pending && !self.rx.is_empty() {
            return Some(IIR_TIMEOUT);
        }
        if self.ier & IER_THRE != 0 && self.thre_pending {
            return Some(IIR_THRE);
        }
        None
    }

    /// The INT output: an enabled interrupt is pending, OUT2 is set and loopback is off. The
    /// board routes this level to the IRQ2 pin.
    #[must_use]
    pub fn irq_line(&self) -> bool {
        self.mcr & MCR_OUT2 != 0 && self.mcr & MCR_LOOP == 0 && self.pending_id().is_some()
    }

    /// Read register `addr & 7`. Reads with side effects (RBR, IIR, LSR) act as the chip does.
    pub fn read(&mut self, addr: u32) -> u8 {
        match addr & 7 {
            REG_DATA if self.dlab() => self.dll,
            REG_DATA => self.read_rbr(),
            REG_IER if self.dlab() => self.dlm,
            REG_IER => self.ier,
            REG_IIR_FCR => self.read_iir(),
            REG_LCR => self.lcr,
            REG_MCR => self.mcr,
            REG_LSR => self.read_lsr(),
            REG_MSR => self.msr(),
            // 7: scratch register (SCR).
            _ => self.scr,
        }
    }

    /// Write register `addr & 7`.
    pub fn write(&mut self, addr: u32, v: u8) {
        match addr & 7 {
            REG_DATA if self.dlab() => self.set_divisor(|d| d.dll = v),
            REG_DATA => self.write_thr(v),
            REG_IER if self.dlab() => self.set_divisor(|d| d.dlm = v),
            REG_IER => self.write_ier(v),
            REG_IIR_FCR => self.write_fcr(v),
            REG_LCR => self.lcr = v,
            REG_MCR => self.mcr = v & MCR_MASK,
            // LSR and MSR are not writable on a 16550 (factory test and modem inputs).
            REG_LSR | REG_MSR => {}
            // 7: scratch register (SCR).
            _ => self.scr = v,
        }
    }

    /// Put received bytes on the line. They arrive one character time apart, the first one a
    /// character time from now (or after the bytes already on the line).
    pub fn rx_push(&mut self, bytes: &[u8]) {
        self.wire.extend(bytes.iter().copied());
        if self.wire_left.is_none() && !self.wire.is_empty() {
            self.wire_left = Some(self.char_cycles());
        }
    }

    /// The next line byte has arrived: it goes to the receive register or FIFO.
    fn arrive(&mut self) {
        if let Some(b) = self.wire.pop_front() {
            self.push_rx(b);
        }
        self.wire_left = (!self.wire.is_empty()).then(|| self.char_cycles());
    }

    fn push_rx(&mut self, b: u8) {
        self.stats.rx_bytes += 1;
        if self.rx.len() >= self.rx_capacity() {
            self.overrun = true;
            self.stats.rx_overruns += 1;
            if self.fifo_enabled {
                // The FIFO keeps its characters; the new one is lost.
                return;
            }
            // The single receive register is overwritten.
            self.rx.clear();
        }
        self.rx.push_back(b);
        if self.fifo_enabled {
            self.rx_timeout = Some(TIMEOUT_CHARS * self.char_cycles());
        }
    }

    fn read_rbr(&mut self) -> u8 {
        let v = self.rx.pop_front().unwrap_or(0);
        self.timeout_pending = false;
        self.rx_timeout = if self.rx.is_empty() || !self.fifo_enabled {
            None
        } else {
            Some(TIMEOUT_CHARS * self.char_cycles())
        };
        v
    }

    fn read_iir(&mut self) -> u8 {
        let fifo = if self.fifo_enabled { IIR_FIFO } else { 0 };
        match self.pending_id() {
            Some(id) => {
                if id == IIR_THRE {
                    self.thre_pending = false;
                }
                fifo | id
            }
            None => fifo | IIR_NONE,
        }
    }

    fn read_lsr(&mut self) -> u8 {
        let mut v = 0;
        if !self.rx.is_empty() {
            v |= LSR_DR;
        }
        if self.overrun {
            v |= LSR_OE;
        }
        if self.thre() {
            v |= LSR_THRE;
        }
        if self.temt() {
            v |= LSR_TEMT;
        }
        self.overrun = false;
        v
    }

    /// MSR: modem inputs are not connected, so only the loopback mapping of MCR is reported
    /// (RTS to CTS, DTR to DSR, OUT1 to RI, OUT2 to DCD). Delta bits are not modelled.
    fn msr(&self) -> u8 {
        if self.mcr & MCR_LOOP == 0 {
            return 0;
        }
        let m = self.mcr;
        ((m & 0x02) << 3) | ((m & 0x01) << 5) | ((m & 0x04) << 4) | ((m & 0x08) << 4)
    }

    fn set_divisor(&mut self, set: impl FnOnce(&mut Self)) {
        set(self);
        self.stats.divisor_writes += 1;
    }

    fn write_ier(&mut self, v: u8) {
        let v = v & 0x0F;
        // Enabling THRE while the holding register is empty raises the interrupt at once.
        let enabling_thre = v & IER_THRE != 0 && self.ier & IER_THRE == 0;
        self.ier = v;
        if enabling_thre && self.thre() {
            self.thre_pending = true;
        }
    }

    fn write_thr(&mut self, v: u8) {
        self.thre_pending = false;
        if self.tx.len() >= self.tx_capacity() {
            // Holding register full: the byte waiting there is overwritten.
            self.tx.pop_back();
            self.stats.tx_overwrites += 1;
        }
        self.tx.push_back(v);
        self.start_next();
    }

    fn write_fcr(&mut self, v: u8) {
        let enable = v & FCR_ENABLE != 0;
        if enable != self.fifo_enabled {
            // Changing the FIFO mode clears both FIFOs.
            self.rx.clear();
            self.rx_timeout = None;
            self.timeout_pending = false;
            if !self.tx.is_empty() {
                self.tx.clear();
                self.thre_pending = true;
            }
        }
        self.fifo_enabled = enable;
        if enable {
            self.trigger_sel = v >> 6;
            if v & FCR_RX_RESET != 0 {
                self.rx.clear();
                self.rx_timeout = None;
                self.timeout_pending = false;
            }
            if v & FCR_TX_RESET != 0 && !self.tx.is_empty() {
                // The shift register keeps its character.
                self.tx.clear();
                self.thre_pending = true;
            }
        }
    }

    /// Move the next holding-register byte into an idle shift register.
    fn start_next(&mut self) {
        if self.tsr.is_some() {
            return;
        }
        if let Some(b) = self.tx.pop_front() {
            self.tsr = Some(b);
            self.tx_left = self.char_cycles();
            if self.tx.is_empty() {
                self.thre_pending = true;
            }
        }
    }

    /// The shifted character is out: log it (or receive it in loopback) and load the next one.
    fn finish_char(&mut self) {
        if let Some(b) = self.tsr.take() {
            self.stats.tx_bytes += 1;
            if self.mcr & MCR_LOOP != 0 {
                self.push_rx(b);
            } else if self.tx_log.len() < TX_LOG_LIMIT {
                self.tx_log.push(b);
            }
        }
        self.start_next();
    }

    /// CPU cycles until the next time-based event (a character leaving the shifter or the receive
    /// timeout), or `None` when nothing is timed.
    #[must_use]
    pub fn cycles_to_event(&self) -> Option<u64> {
        let tx = self.tsr.is_some().then_some(self.tx_left);
        tx.into_iter()
            .chain(self.rx_timeout)
            .chain(self.wire_left)
            .min()
    }

    /// Advance the transmit and receive timers by `cycles` CPU cycles. Events due within the span
    /// are applied in order. The machine calls this from `advance_devices`, and its event cap
    /// keeps every span to at most one event, so the state at each event is exact.
    pub fn tick(&mut self, mut cycles: u64) {
        while cycles > 0 {
            let Some(next) = self.cycles_to_event() else {
                return;
            };
            if next > cycles {
                self.advance(cycles);
                return;
            }
            self.advance(next);
            cycles -= next;
            if self.tsr.is_some() && self.tx_left == 0 {
                self.finish_char();
            }
            if self.rx_timeout == Some(0) {
                self.rx_timeout = None;
                self.timeout_pending = true;
            }
            if self.wire_left == Some(0) {
                self.arrive();
            }
        }
    }

    fn advance(&mut self, cycles: u64) {
        if self.tsr.is_some() {
            self.tx_left -= cycles;
        }
        if let Some(t) = self.rx_timeout.as_mut() {
            *t -= cycles;
        }
        if let Some(t) = self.wire_left.as_mut() {
            *t -= cycles;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chip programmed the way the firmware does it: 8N1 at 31,250 baud, IER and MCR as given.
    fn midi(ier: u8, mcr: u8) -> Uart16550 {
        let mut u = Uart16550::new();
        u.write(REG_LCR, LCR_DLAB);
        u.write(0, 12);
        u.write(1, 0);
        u.write(REG_LCR, 0x03);
        u.write(REG_IER, ier);
        u.write(REG_MCR, mcr);
        u
    }

    const CHAR: u64 = 76_800;

    #[test]
    fn divisor_twelve_is_31250_baud_and_ten_bit_frames() {
        let u = midi(0, 0);
        assert_eq!(u.divisor(), 12);
        assert_eq!(u.baud(), 31_250);
        assert_eq!(u.char_cycles(), CHAR);
    }

    #[test]
    fn stop_and_parity_change_the_frame_length() {
        let mut u = midi(0, 0);
        u.write(REG_LCR, 0x07); // 8 data bits, 2 stop bits
        assert_eq!(u.char_cycles(), 11 * 7680);
        u.write(REG_LCR, 0x0B); // 8 data bits, parity, 1 stop bit
        assert_eq!(u.char_cycles(), 11 * 7680);
        u.write(REG_LCR, 0x00); // 5 bits, 1 stop bit: 7 bits
        assert_eq!(u.char_cycles(), 7 * 7680);
        u.write(REG_LCR, 0x04); // 5 bits, 1.5 stop bits
        assert_eq!(u.char_cycles(), 7 * 7680 + 3840);
    }

    #[test]
    fn dlab_routes_offsets_zero_and_one_to_the_divisor() {
        let mut u = Uart16550::new();
        u.write(REG_LCR, LCR_DLAB);
        u.write(0, 0x34);
        u.write(1, 0x12);
        assert_eq!(u.divisor(), 0x1234);
        assert_eq!(u.read(0), 0x34);
        assert_eq!(u.read(1), 0x12);
        assert_eq!(u.stats.divisor_writes, 2);
        u.write(REG_LCR, 0x03);
        u.write(1, 0x0F);
        assert_eq!(u.ier(), 0x0F);
        assert_eq!(u.read(1), 0x0F);
    }

    #[test]
    fn reset_state_is_empty_with_thre_and_temt() {
        let mut u = Uart16550::new();
        assert_eq!(u.read(REG_LSR), LSR_THRE | LSR_TEMT);
        assert_eq!(u.read(REG_IIR_FCR), IIR_NONE);
        assert!(!u.irq_line());
    }

    #[test]
    fn scratch_and_mcr_store_their_values() {
        let mut u = Uart16550::new();
        u.write(7, 0xA5);
        u.write(REG_MCR, 0xFF);
        assert_eq!(u.read(7), 0xA5);
        assert_eq!(
            u.read(REG_MCR),
            0x1F,
            "only the five modem-control bits are kept"
        );
    }

    #[test]
    fn a_byte_moves_to_the_shifter_at_once_and_is_logged_after_one_character() {
        let mut u = midi(0, 0);
        u.write(0, 0xB0);
        assert!(
            u.thre(),
            "the byte left the holding register for the shifter"
        );
        assert!(!u.temt());
        assert_eq!(u.read(REG_LSR) & LSR_TEMT, 0);
        assert_eq!(u.cycles_to_event(), Some(CHAR));
        u.tick(CHAR - 1);
        assert!(u.tx_log.is_empty());
        u.tick(1);
        assert_eq!(u.tx_log, vec![0xB0]);
        assert_eq!(u.cycles_to_event(), None);
        assert_eq!(u.read(REG_LSR), LSR_THRE | LSR_TEMT);
    }

    #[test]
    fn writes_while_shifting_queue_and_go_out_back_to_back() {
        let mut u = midi(0, 0);
        u.write(0, 0xB0);
        u.write(0, 0x7C);
        assert_eq!(u.read(REG_LSR) & LSR_THRE, 0, "holding register full");
        u.tick(CHAR);
        assert_eq!(u.tx_log, vec![0xB0]);
        assert_eq!(
            u.cycles_to_event(),
            Some(CHAR),
            "the queued byte starts at the completion"
        );
        u.tick(CHAR);
        assert_eq!(u.tx_log, vec![0xB0, 0x7C]);
    }

    #[test]
    fn a_second_write_to_a_full_holding_register_overwrites_it() {
        let mut u = midi(0, 0);
        u.write(0, 0x10);
        u.write(0, 0x20);
        u.write(0, 0x30);
        assert_eq!(u.stats.tx_overwrites, 1);
        u.tick(2 * CHAR);
        assert_eq!(u.tx_log, vec![0x10, 0x30]);
    }

    #[test]
    fn thre_interrupt_follows_ier_and_iir_clears_it() {
        let mut u = midi(0, 0x08);
        assert!(!u.irq_line(), "IER off: no interrupt");
        u.write(REG_IER, IER_THRE);
        assert!(
            u.irq_line(),
            "enabling THRE on an empty holding register interrupts at once"
        );
        assert_eq!(u.read(REG_IIR_FCR), IIR_THRE);
        assert!(
            !u.irq_line(),
            "reading IIR with THRE as the source clears it"
        );
        assert_eq!(u.read(REG_IIR_FCR), IIR_NONE);
    }

    #[test]
    fn writing_thr_clears_thre_and_the_next_transfer_raises_it_again() {
        let mut u = midi(IER_THRE, 0x08);
        assert!(u.irq_line());
        u.write(0, 0x90);
        // The byte moved to the shifter at once, so THRE is back on: the latch is set again.
        assert!(u.irq_line());
        assert_eq!(u.read(REG_IIR_FCR), IIR_THRE);
    }

    #[test]
    fn thre_latch_rises_when_the_last_queued_byte_leaves_the_holding_register() {
        let mut u = midi(0, 0x08);
        u.write(0, 0x10);
        u.write(0, 0x20);
        assert!(!u.irq_line(), "IER off while the second byte waits");
        assert_eq!(u.read(REG_IIR_FCR), IIR_NONE);
        u.write(REG_IER, IER_THRE);
        assert!(!u.irq_line(), "holding register still full: no THRE yet");
        u.tick(CHAR);
        assert!(u.irq_line(), "the second byte moved to the shifter");
        assert_eq!(u.read(REG_IIR_FCR), IIR_THRE);
    }

    #[test]
    fn out2_gates_the_interrupt_output_and_loopback_forces_it_off() {
        let mut u = midi(IER_THRE, 0x00);
        assert!(!u.irq_line(), "OUT2 clear: no INT output");
        u.write(REG_MCR, 0x08);
        assert!(u.irq_line());
        u.write(REG_MCR, 0x18);
        assert!(!u.irq_line(), "loopback disables the INT output");
        u.write(REG_MCR, 0x08);
        assert_eq!(
            u.read(REG_IIR_FCR),
            IIR_THRE,
            "IIR reports the source whatever OUT2 says"
        );
    }

    #[test]
    fn interrupt_priority_is_line_status_then_data_then_timeout_then_thre() {
        let mut u = midi(IER_RDA | IER_RLS | IER_THRE, 0x08);
        u.write(REG_IIR_FCR, 0x01);
        assert_eq!(u.read(REG_IIR_FCR), IIR_FIFO | IIR_THRE, "only THRE so far");
        u.rx_push(&[0x90]);
        u.tick(CHAR);
        assert_eq!(u.read(REG_IIR_FCR), IIR_FIFO | IIR_RDA, "data beats THRE");
        // Filling the FIFO past its 16 places overruns, and line status outranks data.
        u.rx_push(&(0..20).collect::<Vec<u8>>());
        u.tick(20 * CHAR);
        assert_eq!(
            u.read(REG_IIR_FCR),
            IIR_FIFO | IIR_RLS,
            "overrun beats data"
        );
        assert_eq!(u.read(REG_LSR) & LSR_OE, LSR_OE, "LSR reports OE");
        assert_eq!(
            u.read(REG_IIR_FCR),
            IIR_FIFO | IIR_RDA,
            "reading LSR cleared OE"
        );
    }

    #[test]
    fn fifo_holds_sixteen_bytes_and_drops_the_seventeenth() {
        let mut u = midi(0, 0);
        u.write(REG_IIR_FCR, FCR_ENABLE);
        let bytes: Vec<u8> = (1..=17).collect();
        u.rx_push(&bytes);
        u.tick(17 * CHAR);
        assert_eq!(u.stats.rx_overruns, 1);
        let got: Vec<u8> = (0..16).map(|_| u.read(0)).collect();
        assert_eq!(got, (1..=16).collect::<Vec<u8>>());
        assert_eq!(u.read(REG_LSR) & LSR_DR, 0);
    }

    #[test]
    fn without_the_fifo_a_new_byte_overwrites_the_receive_register() {
        let mut u = midi(0, 0);
        u.rx_push(&[0x11, 0x22]);
        assert_eq!(u.read(0), 0, "nothing has arrived yet");
        u.tick(2 * CHAR);
        assert_eq!(u.stats.rx_overruns, 1);
        assert_eq!(u.read(0), 0x22);
        assert_eq!(u.read(0), 0, "empty receive register reads zero");
    }

    #[test]
    fn fifo_trigger_levels_gate_the_data_interrupt() {
        let mut u = midi(IER_RDA, 0x08);
        u.write(REG_IIR_FCR, FCR_ENABLE | 0x80); // trigger 8
        u.rx_push(&[1; 7]);
        u.tick(7 * CHAR);
        assert!(!u.irq_line(), "seven bytes are below the trigger");
        u.rx_push(&[1]);
        u.tick(CHAR);
        assert!(u.irq_line());
        assert_eq!(u.read(REG_IIR_FCR), IIR_FIFO | IIR_RDA);
    }

    #[test]
    fn character_timeout_fires_after_four_character_times() {
        let mut u = midi(IER_RDA, 0x08);
        u.write(REG_IIR_FCR, FCR_ENABLE | 0xC0); // trigger 14, so one byte never reaches it
        u.rx_push(&[0x55]);
        u.tick(CHAR);
        assert!(!u.irq_line());
        assert_eq!(
            u.cycles_to_event(),
            Some(4 * CHAR),
            "the timer starts when the byte arrives"
        );
        u.tick(4 * CHAR - 1);
        assert!(!u.irq_line());
        u.tick(1);
        assert!(u.irq_line());
        assert_eq!(u.read(REG_IIR_FCR), IIR_FIFO | IIR_TIMEOUT);
        // Reading the byte clears the timeout and the timer.
        assert_eq!(u.read(0), 0x55);
        assert!(!u.irq_line());
        assert_eq!(u.cycles_to_event(), None);
    }

    #[test]
    fn loopback_receives_what_is_sent() {
        let mut u = midi(0, MCR_LOOP);
        u.write(0, 0xFE);
        u.tick(CHAR);
        assert!(u.tx_log.is_empty(), "loopback bytes stay inside the chip");
        assert_eq!(u.read(REG_LSR) & LSR_DR, LSR_DR);
        assert_eq!(u.read(0), 0xFE);
    }

    #[test]
    fn msr_maps_the_loopback_lines_and_is_zero_otherwise() {
        let mut u = midi(0, 0x0F);
        assert_eq!(u.read(REG_MSR), 0, "no loopback: modem inputs are open");
        u.write(REG_MCR, MCR_LOOP | 0x0F);
        assert_eq!(u.read(REG_MSR), 0x10 | 0x20 | 0x40 | 0x80);
    }

    #[test]
    fn tick_splits_spans_at_events_and_matches_one_long_span() {
        let mut a = midi(0, 0x08);
        let mut b = midi(0, 0x08);
        for u in [&mut a, &mut b] {
            u.write(2, FCR_ENABLE);
            u.write(0, 0x41);
            u.write(0, 0x42);
            u.write(0, 0x43);
        }
        // One span covering three characters, against a stepwise walk over the same time.
        a.tick(3 * CHAR);
        while let Some(c) = b.cycles_to_event() {
            b.tick(c);
        }
        assert_eq!(a.tx_log, vec![0x41, 0x42, 0x43]);
        assert_eq!(b.tx_log, a.tx_log);
        assert_eq!(a.cycles_to_event(), b.cycles_to_event());
    }

    #[test]
    fn received_bytes_arrive_one_character_time_apart() {
        let mut u = midi(0, 0);
        u.write(REG_IIR_FCR, FCR_ENABLE);
        u.rx_push(&[0x31, 0x32]);
        assert_eq!(u.cycles_to_event(), Some(CHAR));
        u.tick(CHAR - 1);
        assert_eq!(u.read(REG_LSR) & LSR_DR, 0);
        u.tick(1);
        assert_eq!(u.read(REG_LSR) & LSR_DR, LSR_DR);
        assert_eq!(u.stats.rx_bytes, 1);
        u.tick(CHAR);
        assert_eq!(u.stats.rx_bytes, 2);
        assert_eq!(u.read(0), 0x31);
        assert_eq!(u.read(0), 0x32);
    }

    #[test]
    fn snapshot_round_trips_the_engine() {
        let mut u = midi(IER_THRE, 0x08);
        u.write(0, 0x77);
        u.tick(100);
        let bytes = bincode::serde::encode_to_vec(&u, bincode::config::standard()).unwrap();
        let (mut back, _): (Uart16550, usize) =
            bincode::serde::decode_from_slice(&bytes, bincode::config::standard()).unwrap();
        assert_eq!(back.cycles_to_event(), u.cycles_to_event());
        assert_eq!(back.read(REG_IIR_FCR), u.clone().read(REG_IIR_FCR));
    }
}
