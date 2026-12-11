//! A terse D0 microinstruction disassembler for traces.

use super::cpu::Inst;

const ALUF: [&str; 16] = ["B", "A", "A&B", "A|B", "A^B", "A&~B", "A|~B", "A~^B", "A+1", "A+B", "A+B+1", "A-1", "A-B", "A-B-1", "?14", "SALUF"];
const F1: [&str; 16] = ["BBFA", "RS232_", "LoadTimer", "AddToTimer", "f1-4", "LoadPage", "f1-6", "GB", "", "WFA", "BBFB", "WFB", "RF", "BBFBX", "NextInst", "NextData"];
const F2: [&str; 16] = ["RegShift", "StkP_", "FreezeResult", "StackShift", "CycleControl_", "SB_", "DB_", "f2-7", "BranchShift", "SALUF_", "", "MNBR_", "PCF_", "ResetMemErrs", "UseCOutAsCIn", "Printer_"];
const GB: [&str; 16] = ["gb0", "ResetErrors", "IncMPanel", "ClrMPanel", "GenSRClock", "ResetWDT", "Boot", "SetFault", "APC&APCTask_", "Restore", "ResetFault", "UseCTask", "WriteCS0&2", "WriteCS1", "ReadCS", "D0Off"];
const MT: [&str; 16] = ["mt0", "IOFetch4", "ReadPipe", "Refresh", "PFetch1", "PFetch2", "PFetch4", "Input", "PStore1", "PStore2", "PStore4", "Output", "IOFetch16", "IOStore4", "XMap", "IOStore16"];
const JC: [&str; 8] = ["br0", "br1", "br2", "br3", "GoTo", "Call", "Return", "Disp"];

pub fn disasm(i: &Inst) -> String {
    let mut s = String::new();
    let rs = if i.rmod { format!("R{:o}'", i.rsel) } else { format!("R{:o}", i.rsel) };
    if i.mem {
        s += &format!("{}[{},{:o}{}]", MT[i.aluf as usize], rs, i.srcdst(), if i.rmod { format!(",disp {}", i.f2) } else { String::new() });
        if !i.rmod && i.f2 != 0o12 {
            s += &format!(" {}", F2[i.f2 as usize]);
        }
    } else {
        let b = match i.bsel {
            0 => format!("{:o}C", (i.f1 << 4) | i.f2),
            1 => format!("{:o}C", ((i.f1 as u16) << 12) | ((i.f2 as u16) << 8)),
            2 => "T".to_string(),
            _ => format!("T sfd{:o}", (i.f1 << 4) | i.f2),
        };
        let dst = format!("{}{}", if i.lr { format!("{rs}_") } else { String::new() }, if i.lt { "T_" } else { "" });
        s += &format!("{dst}{} [A={rs} B={b}]", ALUF[i.aluf as usize]);
        if i.bsel == 2 {
            if i.f1 == 7 {
                s += &format!(" {}", GB[i.f2 as usize]);
            } else {
                if i.f1 == 5 {
                    s += &format!(" LoadPage[{:o}]", i.f2);
                } else if !F1[i.f1 as usize].is_empty() {
                    s += &format!(" {}", F1[i.f1 as usize]);
                }
                if i.f1 != 5 && !F2[i.f2 as usize].is_empty() {
                    s += &format!(" {}", F2[i.f2 as usize]);
                }
            }
        }
    }
    s += &format!(" {} {:o}", JC[i.jc as usize], i.ja);
    s
}
