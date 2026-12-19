//! The boot servers: a boot file sent to a workstation that asks for it by
//! number.  XNS Boot in its simple form (pages sent one after another)
//! and over SPP (each page pulled by an acknowledgement), and Pup EFTP.

use super::{hex, smash_checksum, store, xns_checksum, BootFile, Pup, PupNet, ET_XNS, SERVER_MAC};
use std::collections::HashMap;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub(super) struct Boot {
    pub(super) files: Vec<BootFile>,
    pub(super) store: Arc<store::FileStore>,
    pub(super) busy: Mutex<Vec<([u8; 6], u64)>>,
    /// SPP boot transfers in progress, by requester and its connection ID.
    pub(super) spp: Mutex<HashMap<([u8; 6], u16), SppBoot>>,
}

/// An SPP-variant boot transfer (BootServerPacket sppRequest, type 3): the
/// file in 512-byte data packets numbered from 0 (the last one padded), each sent when the
/// requester's acknowledgement asks for it, then a close request.
pub(super) struct SppBoot {
    pub(super) name: String,
    pub(super) data: Vec<u8>,
    /// Our connection ID.
    pub(super) mine: u16,
    /// Pages sent so far: the next one to send.
    pub(super) sent: usize,
}

pub(super) const SPP_SYSTEM: u8 = 0x80;
pub(super) const SPP_SEND_ACK: u8 = 0x40;
pub(super) const SST_CLOSE_REQUEST: u8 = 254;
pub(super) const SST_CLOSE_CONFIRM: u8 = 255;

/// An SPP packet in reply to `req` (an IDP packet): to its source, from
/// this server on the network and socket it was sent to.
fn spp_reply(req: &[u8], cc: u8, sst: u8, ids: (u16, u16), seq: u16, ack: u16, data: &[u8]) -> Vec<u8> {
    let mut pkt = vec![0u8; 42];
    pkt[2..4].copy_from_slice(&((42 + data.len()) as u16).to_be_bytes());
    pkt[5] = 5;
    pkt[6..18].copy_from_slice(&req[18..30]);
    pkt[18..22].copy_from_slice(&req[6..10]);
    pkt[22..28].copy_from_slice(&SERVER_MAC);
    pkt[28..30].copy_from_slice(&req[16..18]);
    pkt[30] = cc;
    pkt[31] = sst;
    pkt[32..34].copy_from_slice(&ids.0.to_be_bytes());
    pkt[34..36].copy_from_slice(&ids.1.to_be_bytes());
    pkt[36..38].copy_from_slice(&seq.to_be_bytes());
    pkt[38..40].copy_from_slice(&ack.to_be_bytes());
    pkt.extend_from_slice(data);
    let cs = xns_checksum(&pkt[2..]);
    pkt[0..2].copy_from_slice(&cs.to_be_bytes());
    pkt
}

impl Boot {
    /// A boot file's bytes: a shared folder's file by its server name, or a
    /// host file.  Archive folders serve here whether or not the file
    /// server is on.
    pub(super) fn read(&self, xns: bool, number: u64) -> Option<(String, Vec<u8>)> {
        let bf = self.files.iter().find(|b| b.xns == xns && b.number == number)?;
        let path = bf.path(&self.store)?;
        let data = std::fs::read(&path).ok()?;
        let germ = bf.file.to_ascii_lowercase().split('!').next().is_some_and(|n| n.ends_with(".germ"));
        Some((bf.file.clone(), if germ && xns { smash_checksum(&data) } else { data }))
    }

    /// XNS Boot SimpleRequest (packet type 9): send the file in SimpleData
    /// packets of 512 bytes, numbered from 1, the last one short (possibly
    /// empty), from the socket the request went to.
    pub(super) fn xns(self: &Arc<Self>, net: &Arc<PupNet>, f: &[u8]) {
        let idp = &f[14..];
        if idp.len() >= 42 && idp[5] == 5 {
            self.spp_packet(net, f);
            return;
        }
        if idp.len() < 38 || idp[5] != 9 {
            return;
        }
        let ln = (u16::from_be_bytes([idp[2], idp[3]]) as usize).min(idp.len());
        // (The length a packet states may be less than its own header.)
        let Some(payload) = idp.get(30..ln).filter(|payload| payload.len() >= 8) else { return };
        let bfn = payload[2..8].iter().fold(0u64, |a, &b| a << 8 | b as u64);
        let src_mac: [u8; 6] = f[6..12].try_into().unwrap();
        match u16::from_be_bytes([payload[0], payload[1]]) {
            1 => {}
            3 if payload.len() >= 10 => {
                let theirs = u16::from_be_bytes([payload[8], payload[9]]);
                self.spp_request(net, f, bfn, theirs);
                return;
            }
            t => {
                net.log(format!("xns boot: request type {t} from {} not answered", hex(&src_mac)));
                return;
            }
        }
        net.log(format!("xns boot: request for {bfn:012X} from {}", hex(&src_mac)));
        let Some((name, data)) = self.read(true, bfn) else {
            net.log("xns boot: no such boot file".into());
            return;
        };
        {
            let mut busy = self.busy.lock().unwrap();
            if busy.contains(&(src_mac, bfn)) {
                return;
            }
            busy.push((src_mac, bfn));
        }
        let (me, net, idp) = (self.clone(), net.clone(), idp.to_vec());
        std::thread::spawn(move || {
            net.log(format!("xns boot: sending {name} ({} bytes)", data.len()));
            let mut offs: Vec<usize> = (0..data.len()).step_by(512).collect();
            offs.push(data.len());
            for (k, off) in offs.into_iter().enumerate() {
                let chunk = &data[off..(off + 512).min(data.len())];
                let mut body = 2u16.to_be_bytes().to_vec();
                body.extend_from_slice(&((bfn >> 32) as u16).to_be_bytes());
                body.extend_from_slice(&((bfn >> 16) as u16).to_be_bytes());
                body.extend_from_slice(&(bfn as u16).to_be_bytes());
                body.extend_from_slice(&((k + 1) as u16).to_be_bytes());
                body.extend_from_slice(chunk);
                let mut pkt = vec![0u8; 30];
                pkt[2..4].copy_from_slice(&((30 + body.len()) as u16).to_be_bytes());
                pkt[5] = 9;
                pkt[6..18].copy_from_slice(&idp[18..30]);
                pkt[18..22].copy_from_slice(&idp[6..10]);
                pkt[22..28].copy_from_slice(&SERVER_MAC);
                pkt[28..30].copy_from_slice(&idp[16..18]);
                pkt.extend(body);
                let cs = xns_checksum(&pkt[2..]);
                pkt[0..2].copy_from_slice(&cs.to_be_bytes());
                net.frame(src_mac, ET_XNS, &pkt);
                std::thread::sleep(Duration::from_millis(40));
            }
            net.log(format!("xns boot: sent {name}"));
            std::thread::sleep(Duration::from_secs(2));
            me.busy.lock().unwrap().retain(|x| *x != (src_mac, bfn));
        });
    }

    /// XNS Boot sppRequest (BootServerPacket type 3: file number, the
    /// requester's connection ID): open the connection with a system
    /// packet and send page 0 at once, as Dodo's BootResponder does; the
    /// requester's acknowledgements then pull the following pages.
    pub(super) fn spp_request(self: &Arc<Self>, net: &Arc<PupNet>, f: &[u8], bfn: u64, theirs: u16) {
        let idp = &f[14..];
        let src_mac: [u8; 6] = f[6..12].try_into().unwrap();
        net.log(format!("xns boot: SPP request for {bfn:012X} from {} connection {theirs:04X}", hex(&src_mac)));
        let mut spp = self.spp.lock().unwrap();
        // A repeated request (its first reply lost) starts over.
        if !spp.contains_key(&(src_mac, theirs)) {
            // A requester boots one file at a time: a transfer it began on
            // another connection was abandoned (a reset part-way).
            spp.retain(|(mac, _), _| *mac != src_mac);
            let Some((name, mut data)) = self.read(true, bfn) else {
                net.log("xns boot: no such boot file".into());
                return;
            };
            net.log(format!("xns boot: sending {name} ({} bytes) over SPP", data.len()));
            // The germ takes only whole pages (BootChannelSPP: a data
            // packet of any other size is cGermFunnyPacket).
            data.resize(data.len().div_ceil(512).max(1) * 512, 0);
            let mine = (store::now_unix() as u16 ^ theirs).wrapping_mul(0x9e37) | 1;
            spp.insert((src_mac, theirs), SppBoot { name, data, mine, sent: 0 });
        }
        let s = spp.get_mut(&(src_mac, theirs)).unwrap();
        s.sent = 0;
        let ids = (s.mine, theirs);
        net.frame(src_mac, ET_XNS, &spp_reply(idp, SPP_SYSTEM, 0, ids, 0, 0, &[]));
        let page = &s.data[..s.data.len().min(512)];
        net.frame(src_mac, ET_XNS, &spp_reply(idp, SPP_SEND_ACK, 0, ids, 0, 0, page));
        s.sent = 1;
        if s.data.len() == 512 {
            net.frame(src_mac, ET_XNS, &spp_reply(idp, 0, SST_CLOSE_REQUEST, ids, 1, 0, &[]));
        }
    }

    /// An SPP packet of a boot transfer: an acknowledgement asks for the
    /// page it names (the next one, or the last one again); the last page
    /// is followed by a close request, and a close request or
    /// confirmation from the requester is confirmed and ends the transfer.
    pub(super) fn spp_packet(self: &Arc<Self>, net: &Arc<PupNet>, f: &[u8]) {
        let idp = &f[14..];
        let src_mac: [u8; 6] = f[6..12].try_into().unwrap();
        let rd = |i: usize| u16::from_be_bytes([idp[i], idp[i + 1]]);
        let (sst, theirs, mine, ack) = (idp[31], rd(32), rd(34), rd(38));
        let mut spp = self.spp.lock().unwrap();
        let Some(s) = spp.get_mut(&(src_mac, theirs)).filter(|s| s.mine == mine) else {
            return;
        };
        let ids = (mine, theirs);
        let pages = s.data.len().div_ceil(512);
        match sst {
            0 => {
                // The page asked for: the next one, or the last one again.
                let want = (ack as usize).min(s.sent);
                let want = if want + 1 < s.sent { s.sent - 1 } else { want };
                std::thread::sleep(Duration::from_millis(2));
                if want < pages {
                    let page = &s.data[want * 512..((want + 1) * 512).min(s.data.len())];
                    s.sent = want + 1;
                    net.frame(src_mac, ET_XNS, &spp_reply(idp, SPP_SEND_ACK, 0, ids, want as u16, 0, page));
                }
                // A requester that has every page asks for nothing more:
                // the close request follows the last page unasked.
                if want + 1 >= pages {
                    net.frame(src_mac, ET_XNS, &spp_reply(idp, 0, SST_CLOSE_REQUEST, ids, pages as u16, 0, &[]));
                }
            }
            SST_CLOSE_REQUEST | SST_CLOSE_CONFIRM => {
                net.frame(src_mac, ET_XNS, &spp_reply(idp, 0, SST_CLOSE_CONFIRM, ids, ack, 0, &[]));
                net.log(format!("xns boot: sent {} over SPP", s.name));
                spp.remove(&(src_mac, theirs));
            }
            _ => {}
        }
    }

    /// Pup bootFileSend (244b, boot file number in the low half of the
    /// ID): EFTP the file to the requester in 512-byte EFTPData packets
    /// (30b), each acknowledged (31b), then EFTPEnd (32b).
    pub(super) fn eftp(self: &Arc<Self>, net: &Arc<PupNet>, h: u8, p: &Pup) {
        let bfn = (p.id & 0xffff) as u64;
        net.log(format!("eftp boot: bootFileSend {bfn:o} from {:o}#{:o}#", p.src.net, p.src.host));
        let Some((name, data)) = self.read(false, bfn) else {
            net.log("eftp boot: no such boot file".into());
            return;
        };
        let key = ([0, 0, 0, 0, p.src.host, 0], bfn | (p.src.socket as u64) << 16);
        {
            let mut busy = self.busy.lock().unwrap();
            if busy.contains(&key) {
                return;
            }
            busy.push(key);
        }
        let (me, net, him) = (self.clone(), net.clone(), p.src);
        std::thread::spawn(move || {
            let mysock = 0o40000 + (him.socket & 0o7777);
            let (tx, rx) = channel::<(u8, u32)>();
            let tx = Mutex::new(tx);
            let net3 = net.clone();
            net.listen(h, mysock, Arc::new(move |p: &Pup| {
                if net3.logging && p.ptype != 0o31 {
                    net3.log(format!("eftp boot: type {:o} id {} from {:o}#{:o}#{:o}", p.ptype, p.id, p.src.net, p.src.host, p.src.socket));
                }
                if p.src.host == him.host && p.src.socket == him.socket {
                    let _ = tx.lock().unwrap().send((p.ptype, p.id));
                }
            }));
            // The next page goes a few milliseconds after the last one's
            // acknowledgement, as across a real wire and gateway: the
            // requester's Ethernet takes that long to be listening again,
            // and a page sent sooner is lost and waits for its retry.
            let xfer = |ptype: u8, seq: u32, chunk: &[u8]| -> bool {
                std::thread::sleep(Duration::from_millis(3));
                for _ in 0..80 {
                    net.send(ptype, seq, him, h, mysock, chunk);
                    // A quarter second of the network's time, which stands
                    // still while the machine is paused.
                    let deadline = net.clock.now() + Duration::from_millis(250);
                    while net.clock.now() < deadline {
                        match rx.recv_timeout(Duration::from_millis(10)) {
                            Ok((0o31, id)) if id == seq => return true,
                            Ok((0o33, _)) | Err(RecvTimeoutError::Disconnected) => return false,
                            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                        }
                        if net.gone() {
                            return false;
                        }
                    }
                }
                net.log(format!("eftp boot: no acknowledgement for {seq}"));
                false
            };
            net.log(format!("eftp boot: sending {name} ({} bytes)", data.len()));
            let pages: Vec<&[u8]> = data.chunks(512).collect();
            let mut ok = true;
            for (seq, chunk) in pages.iter().enumerate() {
                if !xfer(0o30, seq as u32, chunk) {
                    ok = false;
                    break;
                }
            }
            if ok {
                xfer(0o32, pages.len() as u32, &[]);
                net.send(0o32, pages.len() as u32, him, h, mysock, &[]);
                net.log(format!("eftp boot: sent {name}"));
            }
            net.unlisten(h, mysock);
            std::thread::sleep(Duration::from_secs(2));
            me.busy.lock().unwrap().retain(|x| *x != key);
        });
    }
}
