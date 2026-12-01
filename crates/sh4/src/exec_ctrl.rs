//! Control and system executor: branches and delay slots, system-register moves, traps,
//! sleep and cache hints.
use crate::Bus;
use crate::cpu::{Cpu, ExResult, Exception, Flow, sr};
use crate::decode::{Op, bank, n, s8imm, s12};

/// Ops that exist only in privileged mode (SR.MD = 1). The GBR forms of LDC/STC are user-mode.
const fn is_privileged(op: Op) -> bool {
    matches!(
        op,
        Op::Rte
            | Op::Sleep
            | Op::Ldtlb
            | Op::LdcSr
            | Op::LdcVbr
            | Op::LdcSsr
            | Op::LdcSpc
            | Op::LdcDbr
            | Op::LdcBank
            | Op::LdcLSr
            | Op::LdcLVbr
            | Op::LdcLSsr
            | Op::LdcLSpc
            | Op::LdcLDbr
            | Op::LdcLBank
            | Op::StcSr
            | Op::StcVbr
            | Op::StcSsr
            | Op::StcSpc
            | Op::StcSgr
            | Op::StcDbr
            | Op::StcBank
            | Op::StcLSr
            | Op::StcLVbr
            | Op::StcLSsr
            | Op::StcLSpc
            | Op::StcLSgr
            | Op::StcLDbr
            | Op::StcLBank
    )
}

impl Cpu {
    /// Read a longword from `@Rn+` (`rn` is the address register) and post-increment it.
    fn pop32<B: Bus>(&mut self, bus: &mut B, rn: usize) -> ExResult<u32> {
        let addr = self.r[rn];
        let v = self.read32(bus, addr)?;
        self.r[rn] = addr.wrapping_add(4);
        Ok(v)
    }

    /// Write a longword to `@-Rn` (`rn` is the address register) and pre-decrement it.
    fn push32<B: Bus>(&mut self, bus: &mut B, rn: usize, v: u32) -> ExResult<()> {
        let addr = self.r[rn].wrapping_sub(4);
        self.write32(bus, addr, v)?;
        self.r[rn] = addr;
        Ok(())
    }

    /// Flow for a conditional branch: `target = PC + 4 + disp8 * 2` when taken.
    fn branch_if(&self, taken: bool, raw: u16, delayed: bool) -> Flow {
        if !taken {
            return Flow::Next;
        }
        let target = self
            .cur_pc
            .wrapping_add(4)
            .wrapping_add(s8imm(raw).wrapping_mul(2));
        if delayed {
            Flow::Delayed(target)
        } else {
            Flow::Jump(target)
        }
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn exec_ctrl<B: Bus>(&mut self, bus: &mut B, op: Op, raw: u16) -> ExResult<Flow> {
        if is_privileged(op) && (self.sr & sr::MD) == 0 {
            return Err(if self.in_slot {
                Exception::SlotIllegal
            } else {
                Exception::Illegal
            });
        }
        let rn = n(raw);
        let next = self.cur_pc.wrapping_add(4);
        match op {
            // ---- branches ----
            Op::Bt => return Ok(self.branch_if(self.t(), raw, false)),
            Op::BtS => return Ok(self.branch_if(self.t(), raw, true)),
            Op::Bf => return Ok(self.branch_if(!self.t(), raw, false)),
            Op::BfS => return Ok(self.branch_if(!self.t(), raw, true)),
            Op::Bra => {
                let target = next.wrapping_add(s12(raw).wrapping_mul(2));
                return Ok(Flow::Delayed(target));
            }
            Op::Bsr => {
                let target = next.wrapping_add(s12(raw).wrapping_mul(2));
                self.pr = next;
                return Ok(Flow::Delayed(target));
            }
            Op::Braf => return Ok(Flow::Delayed(next.wrapping_add(self.r[rn]))),
            Op::Bsrf => {
                let offset = self.r[rn];
                self.pr = next;
                return Ok(Flow::Delayed(next.wrapping_add(offset)));
            }
            Op::Jmp => return Ok(Flow::Delayed(self.r[rn])),
            Op::Jsr => {
                let target = self.r[rn];
                self.pr = next;
                return Ok(Flow::Delayed(target));
            }
            Op::Rts => return Ok(Flow::Delayed(self.pr)),
            Op::Rte => {
                let target = self.spc;
                let saved = self.ssr;
                self.set_sr(saved);
                return Ok(Flow::Delayed(target));
            }

            // ---- traps and system ----
            Op::Trapa => return Err(Exception::Trap((raw & 0xFF) as u8)),
            Op::Clrmac => {
                self.mach = 0;
                self.macl = 0;
            }
            Op::Clrs => self.sr &= !sr::S,
            Op::Sets => self.sr |= sr::S,
            Op::Clrt => self.set_t(false),
            Op::Sett => self.set_t(true),
            Op::Nop | Op::Ldtlb | Op::Ocbi | Op::Ocbp | Op::Ocbwb => {}
            Op::Pref => self.store_queue_flush(bus, self.r[rn]),
            Op::Sleep => self.enter_sleep(),

            // ---- LDC / LDC.L ----
            Op::LdcSr => {
                let v = self.r[rn];
                self.set_sr(v);
            }
            Op::LdcGbr => self.gbr = self.r[rn],
            Op::LdcVbr => self.vbr = self.r[rn],
            Op::LdcSsr => self.ssr = self.r[rn],
            Op::LdcSpc => self.spc = self.r[rn],
            Op::LdcDbr => self.dbr = self.r[rn],
            Op::LdcBank => self.r_bank[bank(raw)] = self.r[rn],
            Op::LdcLSr => {
                let v = self.pop32(bus, rn)?;
                self.set_sr(v);
            }
            Op::LdcLGbr => {
                let v = self.pop32(bus, rn)?;
                self.gbr = v;
            }
            Op::LdcLVbr => {
                let v = self.pop32(bus, rn)?;
                self.vbr = v;
            }
            Op::LdcLSsr => {
                let v = self.pop32(bus, rn)?;
                self.ssr = v;
            }
            Op::LdcLSpc => {
                let v = self.pop32(bus, rn)?;
                self.spc = v;
            }
            Op::LdcLDbr => {
                let v = self.pop32(bus, rn)?;
                self.dbr = v;
            }
            Op::LdcLBank => {
                let v = self.pop32(bus, rn)?;
                self.r_bank[bank(raw)] = v;
            }

            // ---- LDS / LDS.L ----
            Op::LdsMach => self.mach = self.r[rn],
            Op::LdsMacl => self.macl = self.r[rn],
            Op::LdsPr => self.pr = self.r[rn],
            Op::LdsLMach => {
                let v = self.pop32(bus, rn)?;
                self.mach = v;
            }
            Op::LdsLMacl => {
                let v = self.pop32(bus, rn)?;
                self.macl = v;
            }
            Op::LdsLPr => {
                let v = self.pop32(bus, rn)?;
                self.pr = v;
            }

            // ---- STC / STC.L ----
            Op::StcSr => self.r[rn] = self.sr,
            Op::StcGbr => self.r[rn] = self.gbr,
            Op::StcVbr => self.r[rn] = self.vbr,
            Op::StcSsr => self.r[rn] = self.ssr,
            Op::StcSpc => self.r[rn] = self.spc,
            Op::StcSgr => self.r[rn] = self.sgr,
            Op::StcDbr => self.r[rn] = self.dbr,
            Op::StcBank => self.r[rn] = self.r_bank[bank(raw)],
            Op::StcLSr => self.push32(bus, rn, self.sr)?,
            Op::StcLGbr => self.push32(bus, rn, self.gbr)?,
            Op::StcLVbr => self.push32(bus, rn, self.vbr)?,
            Op::StcLSsr => self.push32(bus, rn, self.ssr)?,
            Op::StcLSpc => self.push32(bus, rn, self.spc)?,
            Op::StcLSgr => self.push32(bus, rn, self.sgr)?,
            Op::StcLDbr => self.push32(bus, rn, self.dbr)?,
            Op::StcLBank => {
                let v = self.r_bank[bank(raw)];
                self.push32(bus, rn, v)?;
            }

            // ---- STS / STS.L ----
            Op::StsMach => self.r[rn] = self.mach,
            Op::StsMacl => self.r[rn] = self.macl,
            Op::StsPr => self.r[rn] = self.pr,
            Op::StsLMach => self.push32(bus, rn, self.mach)?,
            Op::StsLMacl => self.push32(bus, rn, self.macl)?,
            Op::StsLPr => self.push32(bus, rn, self.pr)?,

            _ => unreachable!("not a Ctrl op: {op:?}"),
        }
        Ok(Flow::Next)
    }
}

#[cfg(test)]
mod tests {
    use crate::Cpu;
    use crate::cpu::sr;
    use crate::testutil::{TestBus, setup};

    const BASE: u32 = 0xA000_0000;
    const NOP: u16 = 0x0009;
    const RTS: u16 = 0x000B;
    const RTE: u16 = 0x002B;
    const SETT: u16 = 0x0018;
    const CLRT: u16 = 0x0008;
    const SLEEP: u16 = 0x001B;

    #[test]
    fn bra_runs_slot_then_jumps_over_skipped_code() {
        // BRA +2 (target BASE+8); slot SETT; CLRT and NOP are skipped.
        let (mut cpu, mut bus) = setup(&[0xA002, SETT, CLRT, NOP, NOP]);
        cpu.set_t(false);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, BASE + 8);
        assert!(cpu.t());
    }

    #[test]
    fn bsr_returns_to_after_slot_with_pr() {
        // 0: BSR +2 (target 8), 2: NOP slot, 4: SETT (return point), 6: NOP,
        // 8: RTS, 10: NOP slot.
        let (mut cpu, mut bus) = setup(&[0xB002, NOP, SETT, NOP, RTS, NOP]);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, BASE + 8);
        assert_eq!(cpu.pr, BASE + 4);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, BASE + 4);
        cpu.step(&mut bus);
        assert!(cpu.t());
        assert_eq!(cpu.pc, BASE + 6);
    }

    #[test]
    fn jsr_and_jmp_through_register() {
        let (mut cpu, mut bus) = setup(&[0x420B, NOP, CLRT, NOP, SETT]); // JSR @R2
        cpu.r[2] = BASE + 8;
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, BASE + 8);
        assert_eq!(cpu.pr, BASE + 4);
        cpu.step(&mut bus);
        assert!(cpu.t());

        let (mut cpu, mut bus) = setup(&[0x432B, NOP, CLRT, NOP, SETT]); // JMP @R3
        cpu.r[3] = BASE + 8;
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, BASE + 8);
        assert_eq!(cpu.pr, 0);
    }

    #[test]
    fn bt_and_bf_taken_and_not_taken() {
        // BT +1 at BASE+2 -> target BASE+8.
        let (mut cpu, mut bus) = setup(&[SETT, 0x8901, CLRT, NOP, NOP]);
        cpu.step(&mut bus);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, BASE + 8);

        let (mut cpu, mut bus) = setup(&[CLRT, 0x8901, NOP, NOP, NOP]);
        cpu.step(&mut bus);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, BASE + 4);

        // BF +1 at BASE+2 -> target BASE+8.
        let (mut cpu, mut bus) = setup(&[CLRT, 0x8B01, NOP, NOP, NOP]);
        cpu.step(&mut bus);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, BASE + 8);

        let (mut cpu, mut bus) = setup(&[SETT, 0x8B01, NOP, NOP, NOP]);
        cpu.step(&mut bus);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, BASE + 4);
    }

    #[test]
    fn bt_s_runs_slot_when_taken_and_bf_s_falls_through() {
        // BT/S +2 at BASE+2 -> target BASE+10; slot CLRT runs.
        let (mut cpu, mut bus) = setup(&[SETT, 0x8D02, CLRT, NOP, NOP, SETT]);
        cpu.step(&mut bus);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, BASE + 10);
        assert!(!cpu.t());

        // BF/S not taken (T = 1): falls through to BASE+4, no slot executed as delayed.
        let (mut cpu, mut bus) = setup(&[SETT, 0x8F02, CLRT, NOP, NOP]);
        cpu.step(&mut bus);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, BASE + 4);
        assert!(cpu.t());
    }

    #[test]
    fn braf_and_bsrf_use_register_offset() {
        // BRAF R1 (R1 = 4): target = BASE+4+4 = BASE+8.
        let (mut cpu, mut bus) = setup(&[0x0123, NOP, CLRT, NOP, SETT]);
        cpu.r[1] = 4;
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, BASE + 8);
        assert_eq!(cpu.pr, 0);

        // BSRF R1: same target, PR = BASE+4.
        let (mut cpu, mut bus) = setup(&[0x0103, NOP, CLRT, NOP, SETT]);
        cpu.r[1] = 4;
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, BASE + 8);
        assert_eq!(cpu.pr, BASE + 4);
    }

    #[test]
    fn rte_restores_sr_and_swaps_banks() {
        let (mut cpu, mut bus) = setup(&[RTE, NOP]);
        // Reset SR selects bank 1 (MD|RB) so R0-R7 hold bank 1 values.
        cpu.r[..8].copy_from_slice(&[0x100, 0x101, 0x102, 0x103, 0x104, 0x105, 0x106, 0x107]);
        cpu.r_bank.copy_from_slice(&[0x200, 0x201, 0x202, 0x203, 0x204, 0x205, 0x206, 0x207]);
        cpu.ssr = sr::MD | sr::T; // RB = 0: bank 0 after return
        cpu.spc = BASE + 0x40;
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, BASE + 0x40);
        assert_eq!(cpu.sr & sr::RB, 0);
        assert!(cpu.t());
        assert_eq!(cpu.r[0], 0x200);
        assert_eq!(cpu.r[7], 0x207);
        assert_eq!(cpu.r_bank[0], 0x100);
        assert_eq!(cpu.r_bank[7], 0x107);
    }

    #[test]
    fn privileged_ops_raise_illegal_in_user_mode() {
        let ops: [u16; 10] = [
            RTE,          // RTE
            0x001B,       // SLEEP
            0x0038,       // LDTLB
            0x400E,       // LDC R0,SR
            0x402E,       // LDC R0,VBR
            0x4007,       // LDC.L @R0+,SR
            0x4003,       // STC.L SR,@-R0
            0x0002,       // STC SR,R0
            0x0022,       // STC VBR,R0
            0x408E,       // LDC R0,R0_BANK
        ];
        for op in ops {
            let (mut cpu, mut bus) = setup(&[op]);
            cpu.set_sr(0);
            cpu.step(&mut bus);
            assert_eq!(cpu.ccn.expevt, 0x180, "opcode {op:#06x}");
        }
    }

    #[test]
    fn gbr_forms_allowed_in_user_mode() {
        let (mut cpu, mut bus) = setup(&[0x401E, 0x0012]); // LDC R0,GBR ; STC GBR,R0
        cpu.set_sr(0);
        cpu.r[0] = 0x8000_1000;
        cpu.step(&mut bus);
        assert_eq!(cpu.gbr, 0x8000_1000);
        cpu.r[0] = 0;
        cpu.step(&mut bus);
        assert_eq!(cpu.r[0], 0x8000_1000);
        assert_eq!(cpu.ccn.expevt, 0);
    }

    #[test]
    fn trapa_enters_handler_and_rte_returns() {
        // NOP, TRAPA #0x20 at BASE+2, NOP.
        let (mut cpu, mut bus) = setup(&[NOP, 0xC320, NOP]);
        cpu.vbr = 0xA000_0800;
        // Handler at vbr+0x100 = 0xA000_0900 (physical 0x900): RTE, NOP slot.
        bus.load_code(0x900, &[RTE, NOP]);
        cpu.step(&mut bus);
        cpu.step(&mut bus);
        assert_eq!(cpu.ccn.tra, 0x80);
        assert_eq!(cpu.ccn.expevt, 0x160);
        assert_eq!(cpu.spc, BASE + 4);
        assert_eq!(cpu.pc, cpu.vbr + 0x100);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, BASE + 4);
    }

    #[test]
    fn branch_in_delay_slot_is_slot_illegal() {
        // BRA +2 whose slot is BSR.
        let (mut cpu, mut bus) = setup(&[0xA002, 0xB000]);
        cpu.step(&mut bus);
        assert_eq!(cpu.ccn.expevt, 0x1A0);
        assert_eq!(cpu.spc, BASE);
    }

    fn irq_cpu(sr_value: u32) -> (Cpu, TestBus) {
        let (mut cpu, mut bus) = setup(&[NOP, NOP]);
        cpu.vbr = BASE;
        cpu.set_sr(sr_value);
        bus.irq = Some((5, 0x400));
        (cpu, bus)
    }

    #[test]
    fn interrupt_accepted_when_above_imask() {
        let (mut cpu, mut bus) = irq_cpu(sr::MD | (4 << 4));
        let saved = cpu.sr;
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, BASE + 0x600);
        assert_eq!(cpu.ccn.intevt, 0x400);
        assert_eq!(bus.acked, [0x400]);
        assert_eq!(cpu.ssr, saved);
        assert_eq!(cpu.spc, BASE);
        assert_ne!(cpu.sr & sr::BL, 0);
    }

    #[test]
    fn interrupt_blocked_by_imask_or_bl() {
        for value in [sr::MD | (5 << 4), sr::MD | sr::BL | (4 << 4)] {
            let (mut cpu, mut bus) = irq_cpu(value);
            cpu.step(&mut bus);
            assert!(bus.acked.is_empty(), "sr {value:#010x}");
            assert_eq!(cpu.pc, BASE + 2);
        }
    }

    #[test]
    fn sleep_holds_pc_until_interrupt() {
        let (mut cpu, mut bus) = setup(&[SLEEP, NOP]);
        cpu.set_sr(sr::MD);
        cpu.step(&mut bus);
        assert!(cpu.is_sleeping());
        assert_eq!(cpu.pc, BASE + 2);
        for _ in 0..3 {
            cpu.step(&mut bus);
        }
        assert!(cpu.is_sleeping());
        assert_eq!(cpu.pc, BASE + 2);
        bus.irq = Some((5, 0x400));
        cpu.step(&mut bus);
        assert!(!cpu.is_sleeping());
        assert_eq!(cpu.pc, cpu.vbr + 0x600);
        assert_eq!(cpu.spc, BASE + 2);
        assert_eq!(bus.acked, [0x400]);
    }

    #[test]
    fn pref_flushes_store_queue_burst() {
        let (mut cpu, mut bus) = setup(&[0x0183, NOP]); // PREF @R1
        cpu.ccn.qacr0 = 0x10;
        cpu.r[1] = 0xE000_0000;
        for i in 0..8u32 {
            cpu.write32(&mut bus, 0xE000_0000 + 4 * i, 0x1000 + i).unwrap();
        }
        cpu.step(&mut bus);
        let expected: Vec<(u32, u32)> = (0..8u32)
            .map(|i| (0x1000_0000 + 4 * i, 0x1000 + i))
            .collect();
        assert_eq!(bus.writes32, expected);
    }

    #[test]
    fn sts_l_pr_and_lds_l_pr_round_trip() {
        let (mut cpu, mut bus) = setup(&[0x4222, 0x4226]); // STS.L PR,@-R2 ; LDS.L @R2+,PR
        cpu.r[2] = 0x8000_0100;
        cpu.pr = 0xDEAD_BEE0;
        cpu.step(&mut bus);
        assert_eq!(cpu.r[2], 0x8000_00FC);
        assert_eq!(bus.peek32(0xFC), 0xDEAD_BEE0);
        cpu.pr = 0;
        cpu.step(&mut bus);
        assert_eq!(cpu.r[2], 0x8000_0100);
        assert_eq!(cpu.pr, 0xDEAD_BEE0);
    }

    #[test]
    fn ldc_l_sr_increments_selected_bank_register() {
        let (mut cpu, mut bus) = setup(&[0x4207]); // LDC.L @R2+,SR
        cpu.set_sr(sr::MD); // bank 0 visible
        cpu.r[2] = 0x8000_0100;
        cpu.r_bank[2] = 0x1234;
        bus.poke32(0x100, sr::MD | sr::RB);
        cpu.step(&mut bus);
        assert_ne!(cpu.sr & sr::RB, 0);
        // The increment hit bank 0 before the swap, so bank 1 is now visible.
        assert_eq!(cpu.r[2], 0x1234);
        assert_eq!(cpu.r_bank[2], 0x8000_0104);
    }

    #[test]
    fn flag_and_mac_ops() {
        let (mut cpu, mut bus) = setup(&[SETT, CLRT, 0x0058, 0x0048, 0x0028]); // SETT CLRT SETS CLRS CLRMAC
        cpu.mach = 5;
        cpu.macl = 7;
        cpu.step(&mut bus);
        assert!(cpu.t());
        cpu.step(&mut bus);
        assert!(!cpu.t());
        cpu.step(&mut bus);
        assert_ne!(cpu.sr & sr::S, 0);
        cpu.step(&mut bus);
        assert_eq!(cpu.sr & sr::S, 0);
        cpu.step(&mut bus);
        assert_eq!((cpu.mach, cpu.macl), (0, 0));
    }
}
