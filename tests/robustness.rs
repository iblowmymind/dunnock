//! Nothing a user's files or a guest's output can contain makes the
//! emulator panic or run out of memory: malformed disk images are refused,
//! parsers reject what they cannot read, and printers hold only so much.
//!
//! The inputs are pseudo-random but fixed, so a failure repeats.

use dunnock::config::Config;
use dunnock::host::media::floppy::FloppyImage;
use dunnock::host::print::{diablo::DiabloPrinter, laser4045::Laser4045, text::TextPrinter, Paper};
use dunnock::machine::{self, Model};

/// A fixed sequence of pseudo-random numbers (xorshift).
struct Random(u64);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 24) as u32
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }
}

#[test]
fn text_parsers_refuse_what_they_cannot_read() {
    let mut random = Random(0x243f_6a88_85a3_08d3);
    let alphabet: Vec<char> = "abzAZ09 =.,:;[]<>!*#-_+/\\'\"()\n\r\t\0@^|~éß€ 12345yYmMdDhHsS".chars().collect();
    let dir = std::env::temp_dir().join(format!("dunnock-robust-cfg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sections = ["machine", "disks", "6085", "time", "display", "boot", "alto", "localnet", "network", "serial"];
    let keys = [
        "name", "type", "memory", "rigid", "floppy", "mode", "offset", "date_time", "scale", "device", "disk_type", "bad_pages", "option1", "host_id",
        "controller", "trident0", "rs232", "interface", "time_offset", "ram", "system_type", "control_store", "installed_memory",
    ];
    for round in 0..8000 {
        let len = random.next() as usize % 40;
        let s: String = (0..len).map(|_| alphabet[random.next() as usize % alphabet.len()]).collect();
        if let Some(offset) = dunnock::config::ClockOffset::parse(&s) {
            let _ = (offset.apply(0), offset.apply(i64::MAX / 4), offset.to_string());
        }
        if let Some(date) = dunnock::config::DateTime::parse(&s) {
            let _ = (date.unix_seconds(), date.to_string());
        }
        let _ = dunnock::config::parse_host_id(&s);
        let _ = dunnock::frontend::console::parse(&s);
        let _ = dunnock::input::Key::from_name(&s);
        let _ = dunnock::host::serial::Link::check(&s);
        let _ = dunnock::host::print::Paper::by_name(&s);
        let _ = dunnock::localnet::BootFile::parse(&s);
        let _ = dunnock::localnet::store::Share::parse(&s);
        if round % 20 == 0 {
            let _ = dunnock::machine::dolphin::altopack::AltoPack::parse(&random.bytes(2000));
            let file = dir.join("c.cfg");
            let text: String = (0..12)
                .map(|i| match i % 4 {
                    0 => format!("[{}]\n", sections[random.next() as usize % sections.len()]),
                    _ => format!("{} = {s}\n", keys[random.next() as usize % keys.len()]),
                })
                .collect();
            std::fs::write(&file, text).unwrap();
            let (config, _warnings) = Config::load(&file);
            let _ = (config.to_text(), config.tod_seconds(), config.images(), config.alternate_boot_label(), config.display_name());
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn printers_hold_only_so_much_of_whatever_a_guest_sends() {
    let mut random = Random(0x1357_9bdf_0246_8ace);
    for _ in 0..400 {
        // Weighted towards escapes and control characters, where the
        // printers' own parsers are.
        let len = random.next() as usize % 4000;
        let sent: Vec<u8> = (0..len)
            .map(|_| match random.next() % 6 {
                0 => 0x1b,
                1 => (random.next() % 32) as u8,
                2 => b'+',
                3 => b'0' + (random.next() % 10) as u8,
                _ => random.next() as u8,
            })
            .collect();
        let mut text = TextPrinter::new("text", Paper::LETTER);
        text.write(&sent);
        let mut diablo = DiabloPrinter::new("diablo", Paper::A4);
        diablo.write(&sent);
        let _ = diablo.take_replies(100);
        let mut laser = Laser4045::new("laser");
        laser.keep_jobs = true;
        laser.write(&[0x1b, b'+', 1]);
        laser.write(&sent);
        // Taken here, so that nothing is left to print when they are dropped.
        let jobs = text.take_job().into_iter().chain(diablo.take_job()).chain(laser.take_jobs());
        for job in jobs {
            assert!(job.pages.len() <= dunnock::host::print::MAX_JOB_PAGES);
            assert!(job.to_pdf().len() < 64 << 20, "a few kilobytes in made megabytes out");
        }
    }
}

#[test]
fn malformed_disk_images_are_refused_or_survived() {
    let dir = std::env::temp_dir().join(format!("dunnock-robust-disks-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut random = Random(0x1234_5678_9abc_def1);
    for model in Model::ALL {
        let mut images: Vec<Vec<u8>> = vec![Vec::new(), vec![0], vec![0xff; 3], random.bytes(1024), b"DUNTRID1\x02".to_vec(), b"IMD 1.18: x\x1a\x05\x00\x00\x10\x02".to_vec()];
        // One good disk of the model, cut short and with its start overwritten.
        if let Some((kind, _)) = machine::disk_types(model).first() {
            let good = dir.join("good.dsk");
            let _ = std::fs::remove_file(&good);
            if machine::new_disk(model, kind, &good, 0xaa01_2345).is_ok() {
                let mut disk = std::fs::read(&good).unwrap();
                disk.truncate(400_000);
                images.push(disk[..disk.len() / 2].to_vec());
                disk[..64].copy_from_slice(&random.bytes(64));
                images.push(disk);
            }
        }
        for image in &images {
            let file = dir.join("bad.dsk");
            std::fs::write(&file, image).unwrap();
            let pack = file.display().to_string();
            let in_each_drive = [
                Config { model, hard_disk: Some(file.clone()), ..Config::default() },
                Config { model, floppy: Some(file.clone()), floppy2: Some(file.clone()), ..Config::default() },
                Config { model, trident_controller: true, options: [("alto.disk1".to_string(), pack.clone()), ("alto.trident0".to_string(), pack)].into(), ..Config::default() },
            ];
            for config in in_each_drive {
                // An error is the right answer; so is a machine that runs.
                if let Ok(mut machine) = machine::create(&config) {
                    machine.run_for(5_000_000);
                    let _ = FloppyImage::load(&file).and_then(|floppy| machine.insert_floppy(machine::FloppyDrive::First, Some(floppy)));
                    machine.run_for(1_000_000);
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// An 860 system disc is a program: whatever its load records and links
/// say, and whatever the processor then runs, the machine stands.
#[test]
fn malformed_860_system_discs_are_refused_or_survived() {
    use dunnock::host::media::floppy::{Mode, Track};
    use dunnock::machine::x860;
    let crc = |bytes: &[u8]| bytes.iter().fold(0xffff_u16, |crc, byte| (0..8).fold(crc ^ u16::from(*byte) << 8, |crc, _| if crc & 0x8000 != 0 { crc << 1 ^ 0x1021 } else { crc << 1 }));
    let path = std::env::temp_dir().join(format!("dunnock-robust-860-{}.imd", std::process::id()));
    let mut random = Random(0x0860_0860_0860_0860);
    let mut started = 0;
    for round in 0..300 {
        let mut disc = FloppyImage::blank(&path, 3);
        let mut track = Track::formatted(Mode::Fm500, 1, 0, 8, 512, 0);
        for sector in &mut track.sectors {
            // Every sector is the program's, whichever one follows.
            let next = random.next() as u8 % 10;
            sector.data[..8].copy_from_slice(&[4, 0, 0, 1, next, 0x28, u8::from(next.is_multiple_of(3)), 0xff]);
            let records = random.bytes(502);
            sector.data[8..510].copy_from_slice(&records);
            for record in sector.data[8..510].as_chunks_mut::<5>().0 {
                record[0] = [3, 6, 7, 8, 9][usize::from(record[0] % 5)];
            }
            if round % 2 == 0 {
                // A program that loads, and then runs whatever it is.
                sector.data[8..14].copy_from_slice(&[9, 0x40, 0, 3, 200, 0xfb]);
                sector.data[213..217].copy_from_slice(&[8, 0x40, 0, 0x10]);
            }
            let sum = crc(&sector.data[..510]);
            sector.data[510..].copy_from_slice(&sum.to_be_bytes());
        }
        disc.set_track(1, 0, track);
        if x860::load(&disc).is_err() {
            continue;
        }
        started += 1;
        std::fs::write(&path, disc.to_imd()).unwrap();
        let mut machine = machine::create(&Config { model: Model::X860, floppy: Some(path.clone()), fast_disks: true, ..Config::default() }).unwrap();
        machine.run_for(20_000_000);
    }
    assert!(started > 50, "{started} discs started");
    let _ = std::fs::remove_file(path);
}
