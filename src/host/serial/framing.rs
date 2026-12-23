//! Frames on a serial link.  A guest that puts its port into the
//! bit-synchronous mode sends frames, and a TCP connection has no
//! boundaries of its own, so each frame crosses it as its length (two
//! octets, high first) and its octets, without flags or check sequence.
//! Drongo's circuits frame packets in the same way.

use super::Link;

/// The incoming side: what has arrived of a frame not yet complete.
#[derive(Default)]
pub struct Framer {
    partial: Vec<u8>,
}

impl Framer {
    pub fn send(link: &mut Link, frames: &[Vec<u8>]) {
        for frame in frames {
            if let Ok(len) = u16::try_from(frame.len()) {
                link.send(&[&len.to_be_bytes()[..], frame].concat());
            }
        }
    }

    /// The next whole frame, if it has arrived.  One longer than `max` is
    /// skipped, as a receiver skips a frame it has no room for.
    pub fn receive(&mut self, link: &mut Link, max: usize) -> Option<Vec<u8>> {
        if !link.connected() {
            // What is left of a frame is worth nothing on the next call.
            self.partial.clear();
            return None;
        }
        loop {
            let need = match self.partial[..] {
                [high, low, ..] => 2 + usize::from(u16::from_be_bytes([high, low])),
                _ => 2,
            };
            if self.partial.len() < need {
                let got = link.receive(need - self.partial.len());
                if got.is_empty() {
                    return None;
                }
                self.partial.extend(got);
            } else if need > 2 {
                let frame = self.partial.split_off(2);
                self.partial.clear();
                if frame.len() <= max {
                    return Some(frame);
                }
            } else if self.partial == [0, 0] {
                self.partial.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::{Duration, Instant};

    fn next(f: &mut Framer, link: &mut Link, max: usize) -> Option<Vec<u8>> {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if let Some(frame) = f.receive(link, max) {
                return Some(frame);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        None
    }

    #[test]
    fn frames_keep_their_boundaries_and_half_a_frame_does_not_outlive_its_call() {
        let mut link = Link::open("listen:0").unwrap();
        let port = link.listening_port().unwrap();
        let mut f = Framer::default();
        let mut far = TcpStream::connect(("127.0.0.1", port)).unwrap();
        far.write_all(&[0, 3, 1, 2, 3, 0, 0, 0, 5, 9, 9, 9, 9, 9, 0, 1, 7, 0, 4, 1, 2]).unwrap();
        assert_eq!(next(&mut f, &mut link, 4), Some(vec![1, 2, 3]));
        assert_eq!(next(&mut f, &mut link, 4), Some(vec![7]), "the empty and the long one are skipped");
        assert_eq!(f.receive(&mut link, 4), None);
        Framer::send(&mut link, &[vec![4, 5], vec![6]]);
        let mut got = [0; 7];
        far.read_exact(&mut got).unwrap();
        assert_eq!(got, [0, 2, 4, 5, 0, 1, 6]);

        drop(far);
        let end = Instant::now() + Duration::from_secs(5);
        while link.connected() && Instant::now() < end {
            assert_eq!(f.receive(&mut link, 4), None);
        }
        assert_eq!(f.receive(&mut link, 4), None, "looked at while nobody is on the line");
        let mut far = TcpStream::connect(("127.0.0.1", port)).unwrap();
        far.write_all(&[0, 1, 8]).unwrap();
        assert_eq!(next(&mut f, &mut link, 4), Some(vec![8]));
    }
}
