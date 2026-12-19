//! Tests of the services end to end, as a machine on the Ethernet sees them.

use super::boot::*;
use super::*;
use std::time::Duration;

#[test]
fn germ_smash_zeroes_checksum() {
    let data: Vec<u8> = (0..2048u32).map(|k| (k * 31 + 7) as u8).collect();
    let s = smash_checksum(&data);
    assert_eq!(pup_checksum(words(&s), 0), 0);
    assert_eq!(&s[..2046], &data[..2046]);
}

#[test]
fn pup_round_trip() {
    let p = Pup { ptype: 0o220, id: 7, dst: PupAddr { net: 5, host: 1, socket: 4 }, src: PupAddr { net: 5, host: 0o100, socket: 0o1234 }, data: b"Cyan".to_vec() };
    let q = parse_pup(&make_pup(&p)).unwrap();
    assert_eq!((q.ptype, q.id, q.dst, q.src, q.data), (p.ptype, p.id, p.dst, p.src, p.data));
}

#[test]
fn boot_specs() {
    let b = BootFile::parse("xns AA000010 [Cyan]<Cedar6.1>Top>DLion.germ").unwrap();
    assert_eq!((b.xns, b.number), (true, 0xAA00_0010));
    assert_eq!(BootFile::parse(&b.spec()), Some(b));
    let b = BootFile::parse("pup 5060 /tmp/x.pb").unwrap();
    assert_eq!((b.xns, b.number, b.spec().as_str()), (false, 0o5060, "pup 5060 /tmp/x.pb"));
}

/// Name lookup and the time over the 10 Mb Ethernet, as Cedar asks.
/// The SPP variant of the XNS boot protocol, as the XGV-PC germ asks
/// for a boot file: a broadcast sppRequest opens the connection, each
/// acknowledgement pulls the next page (or the last one again), and a
/// close request ends the file.
#[test]
fn xns_boot_over_spp() {
    let dir = std::env::temp_dir().join(format!("dunnock-sppboot-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Test.boot");
    let data: Vec<u8> = (0..1300u32).map(|i| (i * 7) as u8).collect();
    std::fs::write(&path, &data).unwrap();
    let bf = BootFile::parse(&format!("xns AA000E20 {}", path.display())).unwrap();
    let s = services::Services { xns_boot: true, boot_files: vec![bf], ..Default::default() };
    let me = [0, 0, 0xaa, 1, 2, 3];
    let mut l = LocalLink::start(s, 0, me);
    let idp = |dst: [u8; 6], ptype: u8, body: &[u8]| -> Vec<u8> {
        let mut f = dst.to_vec();
        f.extend_from_slice(&me);
        f.extend_from_slice(&ET_XNS);
        let mut p = vec![0u8; 30];
        p[0..2].copy_from_slice(&[0xff, 0xff]);
        p[2..4].copy_from_slice(&((30 + body.len()) as u16).to_be_bytes());
        p[5] = ptype;
        p[10..16].copy_from_slice(&dst);
        p[16..18].copy_from_slice(&10u16.to_be_bytes());
        p[22..28].copy_from_slice(&me);
        p[28..30].copy_from_slice(&0x1234u16.to_be_bytes());
        p.extend_from_slice(body);
        f.extend(p);
        f
    };
    let recv = |l: &mut LocalLink| -> Vec<u8> {
        for _ in 0..200 {
            if let Some(r) = l.poll() {
                return r[14..].to_vec();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no answer");
    };
    let rd = |p: &[u8], i: usize| u16::from_be_bytes([p[i], p[i + 1]]);
    let check = |p: &[u8]| {
        assert_eq!(xns_checksum(&p[2..rd(p, 2) as usize]), rd(p, 0));
        assert_eq!(p[5], 5);
        assert_eq!(&p[10..18], &[0, 0, 0xaa, 1, 2, 3, 0x12, 0x34]);
        assert_eq!(&p[22..30], &[0, 0, 0xaa, 0, 0, 0x86, 0, 10]);
    };
    let req = [0u16, 3, 0, 0xAA00, 0x0E20, 0x4321, 0];
    let req: Vec<u8> = req[1..].iter().flat_map(|w| w.to_be_bytes()).collect();
    l.send(&idp([0xff; 6], 9, &req));
    let open = recv(&mut l);
    check(&open);
    assert_eq!((open[30], open[31], rd(&open, 34), rd(&open, 36)), (SPP_SYSTEM, 0, 0x4321, 0));
    let mine = rd(&open, 32);
    let mut got = Vec::new();
    let mut page = recv(&mut l);
    let ack = |seq: u16| -> Vec<u8> {
        let body: Vec<u8> = [0x8000u16, 0x4321, mine, 0, seq, 4].iter().flat_map(|w| w.to_be_bytes()).collect();
        idp(SERVER_MAC, 5, &body)
    };
    for seq in 0..3u16 {
        check(&page);
        assert_eq!((page[30] & SPP_SEND_ACK, page[31], rd(&page, 36)), (SPP_SEND_ACK, 0, seq));
        let body = page[42..rd(&page, 2) as usize].to_vec();
        if seq == 1 {
            // A lost page: acknowledging the last one again resends it.
            l.send(&ack(seq));
            let again = recv(&mut l);
            assert_eq!((rd(&again, 36), &again[42..rd(&again, 2) as usize]), (seq, &body[..]));
        }
        got.extend(body);
        l.send(&ack(seq + 1));
        page = recv(&mut l);
    }
    // The last page is padded: the germ takes only whole pages.
    assert_eq!(got[..data.len()], data[..]);
    assert_eq!((got.len(), got[data.len()..].iter().all(|&b| b == 0)), (1536, true));
    check(&page);
    assert_eq!((page[31], rd(&page, 36), rd(&page, 2)), (SST_CLOSE_REQUEST, 3, 42));
    // The close followed the last page unasked; asking past the end repeats it.
    let repeat = recv(&mut l);
    assert_eq!((repeat[31], rd(&repeat, 36)), (SST_CLOSE_REQUEST, 3));
    let mut close = ack(4);
    close[14 + 31] = SST_CLOSE_CONFIRM;
    l.send(&close);
    assert_eq!(recv(&mut l)[31], SST_CLOSE_CONFIRM);
    std::fs::remove_dir_all(&dir).ok();
}

/// A server waiting on a connection ends as soon as the machine lets
/// go of its network, not two minutes later.
#[test]
fn servers_stop_with_the_machine() {
    let (tx, _rx) = channel();
    let (net, _) = start_pup_services(Output::Ethernet3(tx), PUP_NET, services::Services::default(), 0, 0, false);
    let (done_tx, done) = channel();
    let done_tx = Mutex::new(done_tx);
    bsp::listen(&net, 1, 0o777, Arc::new(move |c: &bsp::Conn| {
        let token = c.next_token().map(drop);
        let _ = done_tx.lock().unwrap().send(token.is_err());
        token
    }));
    let rfc = Pup { ptype: bsp::RFC, id: 7, dst: PupAddr { net: 0, host: 1, socket: 0o777 }, src: PupAddr { net: 0, host: 0o100, socket: 0o4000 }, data: Vec::new() };
    let handler = net.st.lock().unwrap().handlers.get(&(1, 0o777)).cloned().unwrap();
    handler(&rfc);
    assert!(done.recv_timeout(Duration::from_millis(300)).is_err(), "the server waits for the user");
    net.hang_up();
    assert_eq!(done.recv_timeout(Duration::from_secs(2)), Ok(true));
}

/// Each boot a requester abandoned (a reset part-way) used to stay in
/// the table, with its copy of the boot file, for good.
#[test]
fn an_abandoned_spp_boot_is_forgotten_when_the_requester_starts_another() {
    let dir = std::env::temp_dir().join(format!("dunnock-sppleak-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Test.boot");
    std::fs::write(&path, [7u8; 2000]).unwrap();
    let bf = BootFile::parse(&format!("xns AA000E20 {}", path.display())).unwrap();
    let s = services::Services { xns_boot: true, boot_files: vec![bf], ..Default::default() };
    let (tx, _rx) = channel();
    let (net, boot) = start_pup_services(Output::Ethernet10(tx), PUP_NET, s, 0, 0, true);
    let request = |connection: u16| {
        let mut f = vec![0xff; 6];
        f.extend_from_slice(&[0, 0, 0xaa, 1, 2, 3]);
        f.extend_from_slice(&ET_XNS);
        let mut idp = vec![0u8; 30];
        idp[2..4].copy_from_slice(&42u16.to_be_bytes());
        idp[5] = 9;
        f.extend(idp);
        f.extend([3u16, 0, 0xAA00, 0x0E20, connection, 0].iter().flat_map(|w| w.to_be_bytes()));
        f
    };
    for connection in [0x4321, 0x4322, 0x4323] {
        boot.xns(&net, &request(connection));
    }
    let spp = boot.spp.lock().unwrap();
    assert_eq!(spp.keys().map(|k| k.1).collect::<Vec<_>>(), [0x4323]);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn names_and_time() {
    let s = services::Services { grapevine: true, client_name: "Workstation".into(), ..Default::default() };
    let me = [0, 0, 0xaa, 1, 2, 3];
    let mut l = LocalLink::start(s, 0, me);
    let p = Pup { ptype: 0o220, id: 9, dst: PupAddr { net: 0, host: 0, socket: 4 }, src: PupAddr { net: 0, host: 0o100, socket: 0o777 }, data: b"GrapevineRServer".to_vec() };
    let mut f = vec![0xff; 6];
    f.extend_from_slice(&me);
    f.extend_from_slice(&ET_PUP);
    f.extend(make_pup(&p));
    l.send(&f);
    let mut got = None;
    for _ in 0..100 {
        if let Some(r) = l.poll() {
            got = Some(r);
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let r = got.expect("an answer");
    assert_eq!(&r[0..6], &me);
    let q = parse_pup(&r[14..]).unwrap();
    assert_eq!(q.ptype, 0o221);
    assert_eq!(q.data, [PUP_NET, 1, 0, 0, 0, 0o50]);
}

#[test]
fn pup_time_uses_the_time_servers_own_offset() {
    let s = services::Services { pup_time: true, ..Default::default() };
    let me = [0, 0, 0xaa, 1, 2, 3];
    let mut link = LocalLink::start_with_time_clock(s, -40 * 365 * 86_400, 3600, me);
    let p = Pup { ptype: 0o206, id: 10, dst: PupAddr { net: 0, host: 0, socket: 4 }, src: PupAddr { net: 0, host: 0o100, socket: 0o777 }, data: Vec::new() };
    let mut f = vec![0xff; 6];
    f.extend_from_slice(&me);
    f.extend_from_slice(&ET_PUP);
    f.extend(make_pup(&p));
    link.send(&f);
    let mut got = None;
    for _ in 0..100 {
        if let Some(r) = link.poll() {
            got = Some(r);
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let reply = parse_pup(&got.expect("a time answer")[14..]).unwrap();
    assert_eq!(reply.ptype, 0o207);
    let served = u32::from_be_bytes(reply.data[0..4].try_into().unwrap()) as i64;
    let expected = store::now_unix() + 3600 + SECONDS_1901_TO_1970;
    assert!((served - expected).abs() < 5, "served {served}, expected about {expected}");
}

/// Multi-host Pup FTP over the 3 Mb/s Ethernet bridge: two servers sharing
/// the same volume name (`eris` and `phylum` both publishing `<Lisp>`) get
/// distinct Pup hosts and serve their own files.
#[test]
fn multihost_ftp_over_three_megabit_ethernet() {
    let base = std::env::temp_dir().join(format!("dunnock-pup3-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let eris_dir = base.join("eris-lisp");
    let phylum_dir = base.join("phylum-lisp");
    std::fs::create_dir_all(&eris_dir).unwrap();
    std::fs::create_dir_all(&phylum_dir).unwrap();
    std::fs::write(eris_dir.join("Harmony.txt"), b"from-eris").unwrap();
    std::fs::write(phylum_dir.join("Lyric.txt"), b"from-phylum").unwrap();

    let s = services::Services {
        file_server: true,
        shares: vec![
            store::Share { server: "eris".into(), volume: "Lisp".into(), dir: eris_dir },
            store::Share { server: "phylum".into(), volume: "Lisp".into(), dir: phylum_dir },
        ],
        ..Default::default()
    };
    let mut pup3 = Pup3::new(1, s, 0);
    let send_3mb = |pup3: &mut Pup3, dst_host: u8, socket: u32, ptype: u8, id: u32, data: Vec<u8>| {
        let p = Pup {
            ptype, id, data,
            dst: PupAddr { net: 1, host: dst_host, socket },
            src: PupAddr { net: 1, host: 0o100, socket: 0o777 },
        };
        let mut frame = vec![u16::from_be_bytes([dst_host, 0o100]), u16::from_be_bytes(ET_PUP)];
        frame.extend(words(&make_pup(&p)));
        assert!(pup3.receive(&frame, 10_000_000));
    };
    let recv_pup = |pup3: &Pup3| {
        let frame = pup3.replies.recv_timeout(Duration::from_secs(2)).unwrap();
        let bytes: Vec<u8> = frame[2..].iter().flat_map(|w| w.to_be_bytes()).collect();
        parse_pup(&bytes).unwrap()
    };

    // Gateway reply fills in dst.net (for Alto BCPL Pup) and src.net (for Cedar),
    // and is held for the 2 ms 3 Mb/s turnaround before poll() delivers it.
    let gw_req = Pup {
        ptype: 0o200, id: 0, data: Vec::new(),
        dst: PupAddr { net: 0, host: 0, socket: 2 },
        src: PupAddr { net: 0, host: 0o100, socket: 2 },
    };
    let mut gw_req_frame = vec![u16::from_be_bytes([0, 0o100]), u16::from_be_bytes(ET_PUP)];
    gw_req_frame.extend(words(&make_pup(&gw_req)));
    assert!(pup3.receive(&gw_req_frame, 10_000_000));
    assert!(pup3.poll(10_000_000).is_none());
    let gw_frame = pup3.poll(12_000_000).expect("gateway reply after 2 ms");
    let gw_bytes: Vec<u8> = gw_frame[2..].iter().flat_map(|w| w.to_be_bytes()).collect();
    let gw = parse_pup(&gw_bytes).unwrap();
    assert_eq!(gw.ptype, 0o201);
    assert_eq!(gw.src.net, 1);
    assert_eq!(gw.dst.net, 1);

    // Name lookup resolves eris and phylum to distinct hosts.
    send_3mb(&mut pup3, 0, 4, 0o220, 1, b"eris".to_vec());
    let eris_addr = recv_pup(&pup3);
    assert_eq!(eris_addr.ptype, 0o221);
    let eris_host = eris_addr.data[1];

    send_3mb(&mut pup3, 0, 4, 0o220, 2, b"phylum".to_vec());
    let phylum_addr = recv_pup(&pup3);
    assert_eq!(phylum_addr.ptype, 0o221);
    let phylum_host = phylum_addr.data[1];
    assert_ne!(eris_host, phylum_host);

    // Retrieve Lyric.txt from phylum over BSP using (Directory Lisp)(Server-Filename Lyric.txt).
    // Like Alto FTP.run, send M_VERSION without an initial ACK first.
    send_3mb(&mut pup3, phylum_host, 3, bsp::RFC, 100, vec![1, 0o100, 0, 0, 0o3, 0o77]);
    let rfc = recv_pup(&pup3);
    assert_eq!(rfc.ptype, bsp::RFC);
    assert_eq!(rfc.src.host, phylum_host);
    let conn_sock = u32::from_be_bytes(rfc.data[2..6].try_into().unwrap());
    // Send M_VERSION (0o10) + version 1 + M_EOC (6) without sending ACK first.
    send_3mb(&mut pup3, phylum_host, conn_sock, bsp::MARK, 100, vec![0o10]);
    send_3mb(&mut pup3, phylum_host, conn_sock, bsp::DATA, 101, b"\x01Alto FTP".to_vec());
    send_3mb(&mut pup3, phylum_host, conn_sock, bsp::AMARK, 110, vec![6]);
    // Server must reply with M_VERSION herald (AMARK 0o10) even before client ACKs.
    let mut saw_version = false;
    for _ in 0..10 {
        let p = recv_pup(&pup3);
        if matches!(p.ptype, bsp::MARK | bsp::AMARK) && p.data == [0o10] {
            saw_version = true;
            let next = p.id.wrapping_add(p.data.len() as u32);
            send_3mb(&mut pup3, phylum_host, conn_sock, bsp::ACK, next, vec![2, 0, 0, 4, 4, 0]);
            break;
        }
    }
    assert!(saw_version);
    // Drain herald text + EOC, ACKing as requested.
    for _ in 0..10 {
        let p = recv_pup(&pup3);
        if matches!(p.ptype, bsp::ADATA | bsp::AMARK) {
            let next = p.id.wrapping_add(p.data.len() as u32);
            send_3mb(&mut pup3, phylum_host, conn_sock, bsp::ACK, next, vec![2, 0, 0, 4, 4, 0]);
        }
        if matches!(p.ptype, bsp::MARK | bsp::AMARK) && p.data == [6] {
            break;
        }
    }
    // Send M_RETRIEVE mark (1) + plist + M_EOC mark (6).
    let plist = b"((Directory Lisp)(Server-Filename Lyric.txt))";
    let base_id = 111u32;
    send_3mb(&mut pup3, phylum_host, conn_sock, bsp::MARK, base_id, vec![1]);
    send_3mb(&mut pup3, phylum_host, conn_sock, bsp::DATA, base_id + 1, plist.to_vec());
    send_3mb(&mut pup3, phylum_host, conn_sock, bsp::AMARK, base_id + 1 + plist.len() as u32, vec![6]);

    // Wait for Here-Is-Property-List (0o13) + EOC (6), then send M_YES (3).
    let mut saw_plist = false;
    for _ in 0..20 {
        let p = recv_pup(&pup3);
        if matches!(p.ptype, bsp::DATA | bsp::ADATA | bsp::MARK | bsp::AMARK) {
            let ack_pos = p.id.wrapping_add(p.data.len() as u32);
            if p.ptype == bsp::MARK || p.ptype == bsp::AMARK {
                if p.data == [0o13] {
                    saw_plist = true;
                }
                if p.data == [6] && saw_plist {
                    send_3mb(&mut pup3, phylum_host, conn_sock, bsp::ACK, ack_pos, vec![2, 0, 0, 4, 4, 0]);
                    break;
                }
            }
            if matches!(p.ptype, bsp::ADATA | bsp::AMARK) {
                send_3mb(&mut pup3, phylum_host, conn_sock, bsp::ACK, ack_pos, vec![2, 0, 0, 4, 4, 0]);
            }
        }
    }
    assert!(saw_plist);

    let pos = base_id + 2 + plist.len() as u32;
    send_3mb(&mut pup3, phylum_host, conn_sock, bsp::MARK, pos, vec![3]);
    send_3mb(&mut pup3, phylum_host, conn_sock, bsp::DATA, pos + 1, vec![0]);
    send_3mb(&mut pup3, phylum_host, conn_sock, bsp::AMARK, pos + 2, vec![6]);

    let mut body = Vec::new();
    let mut in_file = false;
    for _ in 0..20 {
        let p = recv_pup(&pup3);
        if matches!(p.ptype, bsp::MARK | bsp::AMARK) {
            if p.data == [5] {
                in_file = true;
            } else if p.data == [3] && in_file {
                break;
            }
        } else if matches!(p.ptype, bsp::DATA | bsp::ADATA) && in_file {
            body.extend_from_slice(&p.data);
        }
        if matches!(p.ptype, bsp::ADATA | bsp::AMARK) {
            let next = p.id.wrapping_add(p.data.len() as u32);
            send_3mb(&mut pup3, phylum_host, conn_sock, bsp::ACK, next, vec![2, 0, 0, 4, 4, 0]);
        }
    }
    assert_eq!(body, b"from-phylum");
    send_3mb(&mut pup3, phylum_host, conn_sock, bsp::END, 100, Vec::new());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn xns_rip_and_time_v1_v2_responses() {
    // RIP request on socket 1
    let mut rip = vec![0u8; 32];
    rip[2..4].copy_from_slice(&32u16.to_be_bytes());
    rip[5] = IDP_RIP;
    rip[16..18].copy_from_slice(&XNS_RIP_SOCKET.to_be_bytes());
    rip[22..28].copy_from_slice(&[0x00, 0x00, 0xaa, 0x11, 0x22, 0x33]);
    rip[28..30].copy_from_slice(&0x4000u16.to_be_bytes());
    rip[30..32].copy_from_slice(&RIP_REQUEST.to_be_bytes());
    let reply = xns_rip_or_time(&rip, false, 0, &|_| {}).expect("RIP should reply even with xns_time off");
    assert_eq!(reply[5], IDP_RIP);
    assert_eq!(u16::from_be_bytes([reply[30], reply[31]]), RIP_RESPONSE);
    assert_eq!(u16::from_be_bytes([reply[0], reply[1]]), xns_checksum(&reply[2..]));

    // XNS Time v2 request on socket 8 (PEX client type 1, version 2, type 1)
    let mut t2 = vec![0u8; 40];
    t2[2..4].copy_from_slice(&40u16.to_be_bytes());
    t2[5] = IDP_PEX;
    t2[16..18].copy_from_slice(&XNS_TIME_SOCKET.to_be_bytes());
    t2[22..28].copy_from_slice(&[0x00, 0x00, 0xaa, 0x11, 0x22, 0x33]);
    t2[28..30].copy_from_slice(&0x4001u16.to_be_bytes());
    t2[30..34].copy_from_slice(&[0x12, 0x34, 0x56, 0x78]);
    t2[34..36].copy_from_slice(&PEX_CLIENT_TIME.to_be_bytes());
    t2[36..38].copy_from_slice(&2u16.to_be_bytes());
    t2[38..40].copy_from_slice(&1u16.to_be_bytes());
    assert!(xns_rip_or_time(&t2, false, 0, &|_| {}).is_none());
    let reply = xns_rip_or_time(&t2, true, 0, &|_| {}).expect("XNS Time v2 should reply");
    assert_eq!(reply.len(), 30 + 6 + 24);
    assert_eq!(u16::from_be_bytes([reply[34], reply[35]]), PEX_CLIENT_TIME);
    assert_eq!(u16::from_be_bytes([reply[36], reply[37]]), 2);
    assert_eq!(u16::from_be_bytes([reply[38], reply[39]]), 2);
    assert_eq!(u16::from_be_bytes([reply[0], reply[1]]), xns_checksum(&reply[2..]));

    // Legacy Pilot 10 Time v1 request (IDP_OLD_PEX)
    let mut t1 = vec![0u8; 36];
    t1[2..4].copy_from_slice(&36u16.to_be_bytes());
    t1[5] = IDP_OLD_PEX;
    t1[16..18].copy_from_slice(&XNS_TIME_SOCKET.to_be_bytes());
    t1[34..36].copy_from_slice(&PEX_CLIENT_TIME.to_be_bytes());
    let reply = xns_rip_or_time(&t1, true, 0, &|_| {}).expect("XNS Time v1 should reply");
    assert_eq!(reply.len(), 30 + 6 + 16);
    assert_eq!(u16::from_be_bytes([reply[34], reply[35]]), 2);
}

/// Whatever a guest puts on the wire, the servers stay up: a frame that
/// made a server panic would end the thread every later frame goes to,
/// and the machine would be off the network until it was reset.
#[test]
fn no_frame_from_the_guest_stops_the_servers() {
    let dir = std::env::temp_dir().join(format!("dunnock-netfuzz-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Notes.txt"), b"hi").unwrap();
    let share = store::Share { server: "Ivy".into(), volume: "User".into(), dir: dir.clone() };
    let s = services::Services { grapevine: true, file_server: true, xns_boot: true, pup_boot: true, pup_time: true, xns_time: true, shares: vec![share], client_name: "Workstation".into(), ..Default::default() };
    let me = [0, 0, 0xaa, 1, 2, 3];
    let mut l = LocalLink::start(s, 0, me);
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 32) as u32
    };
    let frame = |ether_type: [u8; 2], body: &[u8]| [&[0xff; 6][..], &me, &ether_type, body].concat();
    for round in 0..20000 {
        let len = random() as usize % 120;
        let mut body: Vec<u8> = (0..len).map(|_| random() as u8).collect();
        match round % 4 {
            // A well-formed Pup for a socket something listens on, saying anything.
            0 => {
                let socket = [2, 3, 4, 0o43, 0o50, 0o52, 0o61, 0o40000 + random() % 8][random() as usize % 8];
                let ptype = [bsp::RFC, bsp::DATA, bsp::ACK, bsp::MARK, bsp::END, 0o200, 0o220, 0o244, 0o260, random() as u8][random() as usize % 10];
                let p = Pup { ptype, id: random(), dst: PupAddr { net: 0, host: (random() % 3) as u8, socket }, src: PupAddr { net: 0, host: 0o100, socket: random() % 4 }, data: body };
                l.send(&frame(ET_PUP, &make_pup(&p)));
            }
            // An XNS packet with a plausible header: boot, time, routing, SPP.
            1 => {
                body.resize(body.len().max(30), 0);
                body[5] = [1, 4, 5, 9][random() as usize % 4];
                let claimed = if random() % 2 == 0 { body.len() } else { random() as usize % 700 };
                body[2..4].copy_from_slice(&(claimed as u16).to_be_bytes());
                l.send(&frame(ET_XNS, &body));
            }
            2 => l.send(&frame(ET_PUP_TRANS, &body)),
            _ => l.send(&frame([ET_PUP, ET_XNS][random() as usize % 2], &body)),
        }
        while l.poll().is_some() {}
    }
    // Still answering: the name lookup of `names_and_time`.
    let p = Pup { ptype: 0o220, id: 9, dst: PupAddr { net: 0, host: 0, socket: 4 }, src: PupAddr { net: 0, host: 0o100, socket: 0o777 }, data: b"GrapevineRServer".to_vec() };
    l.send(&frame(ET_PUP, &make_pup(&p)));
    let answered = (0..500).any(|_| {
        std::thread::sleep(Duration::from_millis(10));
        std::iter::from_fn(|| l.poll()).any(|r| parse_pup(&r[14..]).is_some_and(|q| q.ptype == 0o221 && q.id == 9))
    });
    assert!(answered, "the servers stopped answering");
    let _ = std::fs::remove_dir_all(dir);
}

/// A requester acknowledges a boot page only while it still wants one: the
/// 6085 microcode loader and the Pilot germ took the last page and then
/// waited for the close, which the server sent only when asked for the
/// page past the end, so every SPP boot stalled at its last page.
#[test]
fn an_spp_boot_closes_right_after_its_last_page_without_being_asked() {
    let dir = std::env::temp_dir().join(format!("dunnock-sppclose-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Test.boot");
    std::fs::write(&path, [7u8; 1024]).unwrap();
    let bf = BootFile::parse(&format!("xns AA000E20 {}", path.display())).unwrap();
    let s = services::Services { xns_boot: true, boot_files: vec![bf], ..Default::default() };
    let (tx, rx) = channel();
    let (net, boot) = start_pup_services(Output::Ethernet10(tx), PUP_NET, s, 0, 0, true);
    let me = [0, 0, 0xaa, 1, 2, 3];
    let theirs = 0x4321u16;
    let frame = |idp: Vec<u8>| {
        let mut f = vec![0xff; 6];
        f.extend_from_slice(&me);
        f.extend_from_slice(&ET_XNS);
        f.extend(idp);
        f
    };
    let mut request = vec![0u8; 30];
    request[2..4].copy_from_slice(&42u16.to_be_bytes());
    request[5] = 9;
    request.extend([3u16, 0, 0xAA00, 0x0E20, theirs, 0].iter().flat_map(|w| w.to_be_bytes()));
    boot.xns(&net, &frame(request));
    // (cc, sst, seq, data bytes) of each SPP packet sent.
    let sent = |rx: &std::sync::mpsc::Receiver<Vec<u8>>| -> Vec<(u8, u8, u16, usize, u16)> {
        rx.try_iter()
            .map(|f| {
                let idp = &f[14..];
                let rd = |i: usize| u16::from_be_bytes([idp[i], idp[i + 1]]);
                (idp[30], idp[31], rd(36), rd(2) as usize - 42, rd(32))
            })
            .collect()
    };
    let opened = sent(&rx);
    assert_eq!(opened.iter().map(|p| (p.0, p.1, p.2, p.3)).collect::<Vec<_>>(), [(0x80, 0, 0, 0), (0x40, 0, 0, 512)]);
    let mine = opened[0].4;
    // The requester acknowledges page 0, asking for page 1, the last.
    let mut ack = vec![0u8; 42];
    ack[2..4].copy_from_slice(&42u16.to_be_bytes());
    ack[5] = 5;
    ack[30] = 0x80;
    ack[32..34].copy_from_slice(&theirs.to_be_bytes());
    ack[34..36].copy_from_slice(&mine.to_be_bytes());
    ack[38..40].copy_from_slice(&1u16.to_be_bytes());
    ack[40..42].copy_from_slice(&5u16.to_be_bytes());
    boot.xns(&net, &frame(ack));
    let tail = sent(&rx);
    assert_eq!(tail.iter().map(|p| (p.0, p.1, p.2, p.3)).collect::<Vec<_>>(), [(0x40, 0, 1, 512), (0, 254, 2, 0)]);
    std::fs::remove_dir_all(&dir).ok();
}
