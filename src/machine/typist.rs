//! Scripted keyboard and mouse input: the control console's `type`,
//! `key`, `click`; the command line's `--type-text`; the debugging control
//! session.  All of them queue here, and whoever runs the machine feeds
//! the queue between slices.

use super::key_watch::KeyWatch;
use super::Machine;
use crate::input::{Key, MouseButton};
use std::collections::VecDeque;

/// How long scripted keystrokes are held and released.  The guests sample
/// the keyboard rather than queueing transitions (the 6085's Pilot polls the
/// keyboard bitmap), so a stroke shorter than a sampling period can be missed
/// when the machine is busy; these match a brisk human typist.
pub const KEY_HOLD_NS: u64 = 90_000_000;
pub const KEY_GAP_NS: u64 = 70_000_000;
const CLICK_NS: u64 = 100_000_000;
const BUTTON_GAP_NS: u64 = 50_000_000;
const MOUSE_STEP_NS: u64 = 10_000_000;

/// One thing a scripted hand does at the keyboard or mouse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    Key(Key, bool),
    /// A raw code of the emulated keyboard, for keys with no host equivalent.
    Raw(u8, bool),
    Button(MouseButton, bool),
    Move(i32, i32),
}

impl Input {
    /// How long the machine runs after this before the next input.
    fn wait_ns(self) -> u64 {
        match self {
            Input::Key(_, true) | Input::Raw(_, true) => KEY_HOLD_NS,
            Input::Key(_, false) | Input::Raw(_, false) => KEY_GAP_NS,
            Input::Button(_, true) => CLICK_NS,
            Input::Button(_, false) => BUTTON_GAP_NS,
            Input::Move(..) => MOUSE_STEP_NS,
        }
    }
}

/// A thing to do, and what to wait for after it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Wait as long as `Input::wait_ns` says.
    Timed(Input),
    /// A key of a text, going down or up: wait until the guest has seen it.
    Typed(Key, bool),
}

/// What the next step waits for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wait {
    /// The machine's clock to reach this.
    Until(u64),
    /// A key change made at `since` to reach the guest's memory, which had
    /// changed `changes` times.
    Change { since: u64, changes: u64 },
    /// That change to have stood until this time.
    Stand(u64),
    /// The guest to look at its keyboard, from `since` on.
    Look { since: u64 },
    /// The screen to change, since `since`; not looked at before `next`.
    Echo { since: u64, next: u64 },
}

/// The shared speed of typing a text, the same for every machine and all
/// software: each key change lasts at least this long, about 15 characters
/// a second. The slowest guest measured, Star on the 8010, could take 17.
/// What is below only holds a key longer when a guest has not seen it: no
/// speed alone is safe, for guests stop looking, some for seconds.
const TEXT_KEY_NS: u64 = 33_000_000;
/// How long a key change must have stood when the guest looks. Many
/// guests read the keyboard twice, 2 ms apart, and take what is the same
/// both times: a change that came between the two is not yet seen.
const STAND_NS: u64 = 4_000_000;
/// From the guest looking to the next key change: time to read
/// the keyboard that second time.
const SETTLE_NS: u64 = 3_000_000;
/// How long a key change may take to reach the guest's memory: what is not
/// there by then changed nothing (the key was down already), or this guest
/// keeps its keyboard elsewhere.
const ARRIVE_NS: u64 = KEY_HOLD_NS;
/// A guest that takes this long to look has fallen behind.
const SLOW_NS: u64 = 100_000_000;
/// The time it gets to catch up. ViewPoint 2.0, typed at regardless, spent
/// all its time queueing keys, showed nothing for minutes and then lost
/// what its queue had no room for.
const CATCH_UP_NS: u64 = 1_000_000_000;
/// After this many characters the screen must have changed for typing to go
/// on. BravoX goes on reading its keyboard while it gets a part of itself
/// ready, for seconds, shows nothing, and loses what is more than its queue
/// of about 50 characters holds.
const UNSEEN: usize = 8;
/// How often to look at the screen while waiting for that.
const ECHO_NS: u64 = 50_000_000;
/// How long a guest may leave its keyboard unread before typing goes on
/// regardless.
const PATIENCE_NS: u64 = 10_000_000_000;

/// Whether the guest shows what is typed.
#[derive(Debug, PartialEq)]
enum Echo {
    /// It should: the screen as it last changed (empty before the first
    /// key), and the characters typed since.
    Expected { screen: Vec<u32>, unseen: usize },
    /// It does not, as with a password.
    Absent,
}

/// How much of a text has been typed, in characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub typed: usize,
    pub total: usize,
}

/// Scripted input waiting its turn.  `feed` does one step when the
/// machine's own time has reached it, so input advances only as the machine
/// runs (a paused machine gets none) and nothing here ever runs it.
pub struct Typist {
    steps: VecDeque<Step>,
    wait: Wait,
    /// When it last changed a key of a text.
    changed_at: u64,
    /// The keys it holds down.
    down: Vec<Key>,
    progress: Progress,
    echo: Echo,
}

impl Default for Typist {
    fn default() -> Typist {
        Typist {
            steps: VecDeque::new(),
            wait: Wait::Until(0),
            changed_at: 0,
            down: Vec::new(),
            progress: Progress { typed: 0, total: 0 },
            echo: Echo::Expected { screen: Vec::new(), unseen: 0 },
        }
    }
}

impl Typist {
    pub fn push(&mut self, input: Input) {
        self.steps.push_back(Step::Timed(input));
    }

    pub fn extend(&mut self, inputs: impl IntoIterator<Item = Input>) {
        self.steps.extend(inputs.into_iter().map(Step::Timed));
    }

    /// Press and release `key`, holding `modifier` (Shift, Ctrl) if given.
    pub fn stroke(&mut self, key: Key, modifier: Option<Key>) {
        let held = |down| modifier.map(|m| Input::Key(m, down));
        self.extend(held(true).into_iter().chain([Input::Key(key, true), Input::Key(key, false)]).chain(held(false)));
    }

    /// Type `text` on `m`'s keyboard, as fast as the guest reads it. A line
    /// end of any kind is Return; a character the keyboard lacks is typed
    /// as its plain equivalent (`plain`). Returns the characters left out
    /// because they have none, each once.
    pub fn text(&mut self, m: &dyn Machine, text: &str) -> Vec<char> {
        let mut skipped = Vec::new();
        let mut shifted = false;
        for c in text.replace("\r\n", "\n").chars() {
            let keys: Option<Vec<_>> = match m.key_for(c) {
                Some(key) => Some(vec![key]),
                None => plain(c).and_then(|p| p.chars().map(|c| m.key_for(c)).collect()),
            };
            let Some(keys) = keys else {
                if !skipped.contains(&c) {
                    skipped.push(c);
                }
                continue;
            };
            for (key, shift) in keys {
                if shift != shifted {
                    self.steps.push_back(Step::Typed(Key::LShift, shift));
                    shifted = shift;
                }
                self.steps.extend([Step::Typed(key, true), Step::Typed(key, false)]);
                self.progress.total += 1;
            }
        }
        if shifted {
            self.steps.push_back(Step::Typed(Key::LShift, false));
        }
        skipped
    }

    /// Move the mouse in small steps, as a real one reports.
    pub fn mouse(&mut self, dx: i32, dy: i32) {
        let n = (dx.abs().max(dy.abs()) / 8).max(1);
        self.extend((0..n).map(|i| Input::Move(dx * (i + 1) / n - dx * i / n, dy * (i + 1) / n - dy * i / n)));
    }

    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// How far the text being typed is; None when there is none.
    pub fn progress(&self) -> Option<Progress> {
        (self.progress.total > 0).then_some(self.progress)
    }

    /// Forget the rest and let go of the keys held down.
    pub fn stop(&mut self, m: &mut dyn Machine) {
        for key in std::mem::take(self).down {
            m.key(key, false);
        }
    }

    /// Whether the next step's time has come.
    fn ready(&mut self, m: &dyn Machine) -> bool {
        let now = m.now_ns();
        self.wait = match (self.wait, m.key_watch()) {
            // A wait longer than any step asks for means the machine was
            // replaced and its clock started again.
            (Wait::Until(at), _) => return now >= at || at - now > CATCH_UP_NS,
            (Wait::Echo { since, next }, _) => return now < since || now >= next,
            (Wait::Change { changes, .. }, Some(watch)) if watch.changes() > changes => Wait::Stand(now + STAND_NS),
            (Wait::Change { since, .. }, _) => return now < since || now - since >= ARRIVE_NS,
            (Wait::Stand(at), Some(watch)) if now >= at => {
                watch.watch();
                Wait::Look { since: now }
            }
            (Wait::Stand(at), _) => return now >= at || at - now > STAND_NS,
            (Wait::Look { since }, Some(watch)) if watch.looked() => {
                let rest = if now.saturating_sub(since) >= SLOW_NS { CATCH_UP_NS } else { SETTLE_NS };
                Wait::Until((now + rest).max(self.changed_at + TEXT_KEY_NS))
            }
            (Wait::Look { since }, _) => return now < since || now - since >= PATIENCE_NS,
        };
        false
    }

    /// Whether the guest keeps up with the text on its screen; if not, look
    /// again later.
    fn echoed(&mut self, m: &mut dyn Machine) -> bool {
        let Echo::Expected { screen, unseen } = &mut self.echo else { return true };
        if (1..UNSEEN).contains(unseen) {
            return true;
        }
        m.refresh_display();
        let (now, pixels) = (m.now_ns(), &m.framebuffer().pixels);
        if *screen != *pixels {
            screen.clone_from(pixels);
            *unseen = 0;
            return true;
        }
        if *unseen == 0 {
            return true;
        }
        let since = if let Wait::Echo { since, .. } = self.wait { since } else { now };
        if now < since || now - since >= PATIENCE_NS {
            self.echo = Echo::Absent;
            return true;
        }
        self.wait = Wait::Echo { since, next: now + ECHO_NS };
        false
    }

    fn key(&mut self, m: &mut dyn Machine, key: Key, down: bool) {
        self.down.retain(|k| *k != key);
        if down {
            self.down.push(key);
        }
        m.key(key, down);
    }

    /// Do the next step if its time has come.
    pub fn feed(&mut self, m: &mut dyn Machine) {
        if self.steps.is_empty() || !self.ready(m) {
            return;
        }
        let character = matches!(self.steps.front(), Some(Step::Typed(key, true)) if *key != Key::LShift);
        if character && !self.echoed(m) {
            return;
        }
        let now = m.now_ns();
        let Some(step) = self.steps.pop_front() else { return };
        self.wait = match step {
            Step::Timed(input) => {
                match input {
                    Input::Key(k, down) => self.key(m, k, down),
                    Input::Raw(code, down) => m.raw_key(code, down),
                    Input::Button(b, down) => m.mouse_button(b, down),
                    Input::Move(dx, dy) => m.mouse_move(dx, dy),
                }
                Wait::Until(now + input.wait_ns())
            }
            Step::Typed(key, down) => {
                let changes = m.key_watch().map(KeyWatch::changes);
                self.key(m, key, down);
                self.changed_at = now;
                if character {
                    self.progress.typed += 1;
                    if let Echo::Expected { unseen, .. } = &mut self.echo {
                        *unseen += 1;
                    }
                }
                match changes {
                    Some(changes) => Wait::Change { since: now, changes },
                    None => Wait::Until(now + Input::Key(key, down).wait_ns()),
                }
            }
        };
        if self.steps.is_empty() {
            self.progress = Progress { typed: 0, total: 0 };
            self.echo = Echo::Expected { screen: Vec::new(), unseen: 0 };
        }
    }
}

/// What to type for a character no keyboard here has: the nearest plain
/// text, if it has an obvious one.
fn plain(c: char) -> Option<&'static str> {
    const PLAIN: [(&str, &str); 49] = [
        ("‘’‚′`", "'"), ("“”„″«»", "\""), ("‐‑‒–−", "-"), ("—―", "--"), ("…", "..."), ("•·", "*"), ("×", "x"), ("÷", "/"),
        ("\u{a0}\u{2002}\u{2003}\u{2009}\u{202f}", " "), ("\u{85}\u{2028}\u{2029}", "\n"), ("\u{ad}\u{200b}\u{200c}\u{200d}\u{feff}", ""),
        ("©", "(c)"), ("®", "(R)"), ("™", "(TM)"), ("→", "->"), ("≤", "<="), ("≥", ">="), ("≠", "/="),
        ("ÀÁÂÃÄÅĀĂĄ", "A"), ("àáâãäåāăą", "a"), ("Æ", "AE"), ("æ", "ae"), ("ÇĆČ", "C"), ("çćč", "c"), ("ÈÉÊËĒĖĘĚ", "E"), ("èéêëēėęě", "e"),
        ("Ğ", "G"), ("ğ", "g"), ("ÌÍÎÏĪİ", "I"), ("ìíîïīı", "i"), ("Ł", "L"), ("ł", "l"), ("ÑŃŇ", "N"), ("ñńň", "n"),
        ("ÒÓÔÕÖØŌŐ", "O"), ("òóôõöøōő", "o"), ("Œ", "OE"), ("œ", "oe"), ("ŘŔ", "R"), ("řŕ", "r"), ("ŚŞŠȘ", "S"), ("śşšș", "s"),
        ("ß", "ss"), ("ÙÚÛÜŪŮŰ", "U"), ("ùúûüūůű", "u"), ("ÝŸ", "Y"), ("ýÿ", "y"), ("ŹŻŽ", "Z"), ("źżž", "z"),
    ];
    PLAIN.iter().find(|(from, _)| from.contains(c)).map(|(_, to)| *to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::Framebuffer;

    const MS: u64 = 1_000_000;

    /// A guest that reads its keyboard every 16 ms, as the real ones do,
    /// and types what it sees go down.
    struct Guest {
        now: u64,
        fb: Framebuffer,
        watch: Option<KeyWatch>,
        /// The keys down now, and those it saw down when it last looked.
        down: Vec<Key>,
        seen: Vec<Key>,
        typed: Vec<(Key, bool)>,
        /// It neither looks at its keyboard nor draws until then.
        asleep: u64,
        /// It looks at its keyboard, but draws nothing until then.
        blank: u64,
    }

    fn guest() -> Guest {
        let watch = Some(KeyWatch::new(0));
        Guest { now: 0, fb: Framebuffer::new(1, 1), watch, down: vec![], seen: vec![], typed: vec![], asleep: 0, blank: 0 }
    }

    impl Guest {
        fn run(&mut self, typist: &mut Typist, ms: u64) {
            for _ in 0..ms {
                typist.feed(self);
                self.run_for(MS);
            }
        }

        /// Run until all is typed; the milliseconds it took.
        fn finish(&mut self, typist: &mut Typist) -> u64 {
            let start = self.now;
            while !typist.is_empty() {
                self.run(typist, 1);
                assert!(self.now - start < 600_000 * MS, "typing never ends");
            }
            self.run(typist, 50);
            (self.now - start) / MS - 50
        }
    }

    impl Machine for Guest {
        fn name(&self) -> &'static str {
            "guest"
        }
        fn run_for(&mut self, ns: u64) {
            self.now += ns;
            if self.now < self.asleep || !(self.now / MS).is_multiple_of(16) {
                return;
            }
            for word in 0..4 {
                self.watch.iter().for_each(|w| w.read(word));
            }
            let shift = self.down.contains(&Key::LShift);
            let new: Vec<_> = self.down.iter().filter(|k| **k != Key::LShift && !self.seen.contains(k)).map(|&k| (k, shift)).collect();
            self.seen.clone_from(&self.down);
            self.typed.extend(new);
            if self.now >= self.blank {
                self.fb.pixels[0] = self.typed.len() as u32;
            }
        }
        fn now_ns(&self) -> u64 {
            self.now
        }
        fn framebuffer(&self) -> &Framebuffer {
            &self.fb
        }
        fn key(&mut self, key: Key, down: bool) {
            self.down.retain(|k| *k != key);
            if down {
                self.down.push(key);
            }
            self.watch.iter().for_each(|w| w.changed(0));
        }
        fn key_for(&self, c: char) -> Option<(Key, bool)> {
            Key::from_char(c).filter(|_| c != '`')
        }
        fn key_watch(&self) -> Option<&KeyWatch> {
            self.watch.as_ref()
        }
        fn mouse_move(&mut self, _: i32, _: i32) {}
        fn mouse_button(&mut self, _: MouseButton, _: bool) {}
        fn mp_code(&self) -> Option<u16> {
            None
        }
        fn insert_floppy(&mut self, _: crate::machine::FloppyDrive, _: Option<&std::path::Path>) -> std::io::Result<()> {
            Ok(())
        }
        fn save(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn status(&self) -> String {
            String::new()
        }
        fn reconnect(&mut self, _: &crate::config::Config, _: &crate::config::Config) -> Result<(), String> {
            Ok(())
        }
        fn reset(&mut self) {}
    }

    fn keys(text: &str) -> Vec<(Key, bool)> {
        text.chars().filter_map(Key::from_char).collect()
    }

    #[test]
    fn a_text_arrives_whole_at_the_shared_speed() {
        let (mut m, mut typist) = (guest(), Typist::default());
        let text = "Bookkeeper  AABB, 1122!\n".repeat(4);
        assert!(typist.text(&m, &text).is_empty());
        let took = m.finish(&mut typist);
        assert_eq!(m.typed, keys(&text));
        assert!(m.down.is_empty());
        // At 33 ms a key change at the least; 48 when it waits for a look.
        let n = text.len() as u64;
        assert!((n * 66..n * 130).contains(&took), "{took} ms for {n} characters");
    }

    #[test]
    fn a_key_stays_down_until_the_guest_has_looked() {
        let (mut m, mut typist) = (guest(), Typist::default());
        typist.text(&m, "abcdef");
        m.run(&mut typist, 100);
        // Busy for two seconds: a key let go in that time was never typed.
        m.asleep = m.now + 2_000 * MS;
        m.finish(&mut typist);
        assert_eq!(m.typed, keys("abcdef"));
    }

    #[test]
    fn typing_waits_for_a_guest_that_shows_nothing() {
        let (mut m, mut typist) = (guest(), Typist::default());
        let text = "abcdefghijklmnopqrstuvwxyz";
        typist.text(&m, text);
        m.blank = 5_000 * MS;
        m.run(&mut typist, 4_900);
        assert!(m.typed.len() <= UNSEEN, "{} characters in its queue", m.typed.len());
        m.finish(&mut typist);
        assert_eq!(m.typed, keys(text));
        // One that never shows anything still gets it all.
        let mut m = guest();
        m.blank = u64::MAX;
        typist.text(&m, text);
        assert!(m.finish(&mut typist) < 15_000);
        assert_eq!(m.typed, keys(text));
    }

    #[test]
    fn a_guest_that_cannot_be_watched_is_typed_at_slowly() {
        let (mut m, mut typist) = (guest(), Typist::default());
        m.watch = None;
        typist.text(&m, "abab");
        assert!(m.finish(&mut typist) >= 3 * (KEY_HOLD_NS + KEY_GAP_NS) / MS);
        assert_eq!(m.typed, keys("abab"));
    }

    #[test]
    fn line_ends_of_every_kind_are_one_return_and_a_tab_is_tab() {
        let (mut m, mut typist) = (guest(), Typist::default());
        typist.text(&m, "a\r\nb\nc\rd\te");
        m.finish(&mut typist);
        assert_eq!(m.typed, keys("a\nb\nc\nd\te"));
    }

    #[test]
    fn characters_the_keyboard_lacks_become_plain_ones_or_are_named() {
        let (mut m, mut typist) = (guest(), Typist::default());
        assert_eq!(typist.text(&m, "“Señor”… a—b `漢字漢"), ['漢', '字']);
        m.finish(&mut typist);
        assert_eq!(m.typed, keys("\"Senor\"... a--b '"));
        // Every plain equivalent can itself be typed.
        for c in ('\u{80}'..'\u{2300}').filter_map(plain).flat_map(str::chars) {
            assert!(Key::from_char(c).is_some(), "{c:?}");
        }
    }

    #[test]
    fn stopping_lets_go_of_the_keys_and_types_no_more() {
        let (mut m, mut typist) = (guest(), Typist::default());
        typist.text(&m, "ABCDEF");
        while m.down != [Key::LShift, Key::B] {
            m.run(&mut typist, 1);
        }
        assert_eq!(typist.progress(), Some(Progress { typed: 2, total: 6 }));
        typist.stop(&mut m);
        assert_eq!((m.down.len(), typist.progress()), (0, None));
        m.run(&mut typist, 1_000);
        // B went up again before the guest looked.
        assert_eq!(m.typed, keys("A"));
    }
}
