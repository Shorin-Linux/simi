//! From one page to the next: what's only in the old one goes, then what's only in the new one comes, so that they never lie over each other. What both have stays.

use std::time::Instant;

use bowu_ui::paint::{Kind, Quad};

use crate::app::{Act, OWN};
use crate::brush::ease;
use crate::view::El;

/// How long the old page takes to go, when the new one begins to come, and how long that takes, in seconds.
pub const PACE: [f32; 3] = [0.12, 0.12, 0.15];
/// The same when a search is over.
const FOUND: [f32; 3] = [0.25, 0.22, 0.25];
const EASE: [f32; 4] = [0.25, 0.1, 0.25, 1.0];

/// A page that's giving way.
pub struct Turn { pub page: El, pub since: Instant, /** A search was on it. */ pub found: bool, /** What the pointer was on. */ pub hot: String }
impl Turn {
    /// How far it is. Its first step comes at once.
    pub fn at(&self) -> f32 { self.since.elapsed().as_secs_f32() + 0.016 }
    pub fn pace(&self) -> [f32; 3] { if self.found { FOUND } else { PACE } }
    pub fn is_over(&self) -> bool { is_over(self.at(), self.pace()) }
    /// Something of the new page may be seen already.
    pub fn has_come(&self) -> bool { self.at() >= self.pace()[1] }
    /// What's pressed there. Nobody is quick enough to mean what has only just begun to come, so where the old page had a button it's still that one, and nothing if that couldn't be pressed.
    pub fn press(&self, new: &El, x: f32, y: f32) -> Option<Press> {
        if self.page.hit(x, y, &|e| !e.label.is_empty()).is_some() { press(&self.page, x, y) } else if self.has_come() { press(new, x, y) } else { None }
    }
}
pub fn is_over(t: f32, [_, late, come]: [f32; 3]) -> bool { t >= late + come }

/// The buttons there are, and where.
pub fn spots(e: &El) -> Vec<(String, [f32; 4])> {
    fn add(e: &El, v: &mut Vec<(String, [f32; 4])>) { if !e.label.is_empty() { v.push((e.key.clone(), e.rect)); } e.kids.iter().for_each(|k| add(k, v)); }
    let mut v = vec![];
    add(e, &mut v);
    v
}

/// A button that's held down: what it does, what it's called, and where it was.
#[derive(Clone, PartialEq, Debug)]
pub struct Press { pub act: Act, pub key: String, rect: [f32; 4] }
impl Press { pub fn is_on(&self, x: f32, y: f32) -> bool { let r = self.rect; x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3] } }
pub fn press(e: &El, x: f32, y: f32) -> Option<Press> { let e = e.hit(x, y, &|e| e.action.is_some())?; Some(Press { act: e.action?, key: e.key.clone(), rect: e.rect }) }

/// The same thing, although it may have another colour by now, or a card another height. One that moves is another picture every time.
fn alike(a: &Quad, b: &Quad) -> bool {
    let own = |q: &Quad| q.kind == Kind::Apart && q.apart >= OWN;
    let high = if a.kind == Kind::Rect { b.rect[3] } else { a.rect[3] };
    own(a) && own(b) && a.rect == b.rect || Quad { color: b.color, rect: [a.rect[0], a.rect[1], a.rect[2], high], ..*a } == *b
}

/// What there is to see `t` seconds after the change.
pub fn mix(old: &[Quad], new: &[Quad], t: f32, [gone, late, come]: [f32; 3]) -> Vec<Quad> {
    let (mut pairs, mut i) = (Vec::with_capacity(old.len() + new.len()), 0);
    for q in new {
        let Some(n) = old[i..].iter().position(|o| alike(o, q)) else { pairs.push((None, Some(q))); continue };
        pairs.extend(old[i..i + n].iter().map(|o| (Some(o), None)));
        pairs.push((Some(&old[i + n]), Some(q)));
        i += n + 1;
    }
    pairs.extend(old[i..].iter().map(|o| (Some(o), None)));
    // Nothing has to be waited for if nothing goes.
    let late = if pairs.iter().any(|p| p.1.is_none()) { late } else { 0.0 };
    let (gone, over, come) = (1.0 - ease(EASE, t / gone), ease(EASE, t / (late + come)), ease(EASE, (t - late) / come));
    let shown = |q: &Quad, k: f32| { let mut q = *q; q.color[3] = (f32::from(q.color[3]) * k).round() as u8; q };
    pairs.into_iter().filter_map(|p| Some(match p {
        (Some(o), None) => shown(o, gone),
        (None, Some(q)) => shown(q, come),
        (Some(o), Some(q)) if o.apart == q.apart => {
            let mut m = *q;
            m.color = std::array::from_fn(|i| (f32::from(o.color[i]) + (f32::from(q.color[i]) - f32::from(o.color[i])) * over).round() as u8);
            m.rect[3] = o.rect[3] + (q.rect[3] - o.rect[3]) * over;
            m
        }
        (_, q) => *q?,
    })).filter(|q| q.color[3] > 0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bowu_ui::el::{col, el};

    fn q(x: f32, a: u8) -> Quad { Quad { rect: [x, 0.0, 9.0, 9.0], clip: [0.0; 4], uv: [0.0; 4], color: [1, 2, 3, a], radius: 0.0, line: 0.0, kind: Kind::Mask, apart: 0 } }
    #[test]
    fn between_two_pages() {
        let (old, new) = ([q(0.0, 255), q(1.0, 200), q(9.0, 255)], [q(0.0, 255), q(2.0, 100), q(9.0, 255), q(3.0, 100)]);
        let (both, xs) = ([0.0, 9.0], |v: &[Quad]| v.iter().map(|q| q.rect[0]).collect::<Vec<_>>());
        for pace in [PACE, FOUND] {
            let end = pace[1] + pace[2];
            for i in 0..=100 {
                let v = mix(&old, &new, end * i as f32 / 100.0, pace);
                assert!(both.iter().all(|x| v.iter().any(|q| q.rect[0] == *x && q.color[3] == 255)), "what both have stays");
                let most = |at: &[f32]| v.iter().filter(|q| at.contains(&q.rect[0])).map(|q| q.color[3]).max().unwrap_or(0);
                assert!(most(&[1.0]) < 8 || most(&[2.0, 3.0]) == 0, "never one over the other: {v:?}");
            }
            assert_eq!(mix(&old, &new, 0.0, pace), old);
            assert_eq!(xs(&mix(&old, &new, end, pace)), xs(&new));
        }
        assert_eq!(mix(&new, &new, 0.1, PACE), new);
        // Nothing goes, so it comes at once.
        assert!(mix(&old[..1], &old, 0.05, PACE).len() == 3);
    }
    #[test]
    fn what_only_changes_stays_too() {
        // A button that can't be pressed any more never blinks.
        for i in 0..=27 { let a = mix(&[q(0.0, 255)], &[q(0.0, 115)], i as f32 / 100.0, PACE)[0].color[3]; assert!((115..=255).contains(&a)); }
        // A card grows.
        let card = |h: f32| Quad { kind: Kind::Rect, rect: [0.0, 0.0, 9.0, h], ..q(0.0, 255) };
        let v = mix(&[card(10.0)], &[card(20.0)], 0.07, PACE);
        assert!(v.len() == 1 && v[0].color[3] == 255 && v[0].rect[3] > 10.0 && v[0].rect[3] < 20.0, "{v:?}");
        // What moves goes on moving.
        let m = |n: u32, x: f32| Quad { kind: Kind::Apart, apart: n, ..q(x, 255) };
        assert_eq!(mix(&[m(OWN + 1, 0.0), m(3, 5.0)], &[m(OWN + 2, 0.0), m(4, 5.0)], 0.05, PACE)[0], m(OWN + 2, 0.0));
        assert_eq!(mix(&[m(OWN + 1, 0.0), m(3, 5.0)], &[m(OWN + 2, 0.0), m(4, 5.0)], 1.0, PACE), [m(OWN + 2, 0.0), m(4, 5.0)]);
    }
    #[test]
    fn presses_while_it_turns() {
        // Something at `x`, called `key`.
        let page = |v: &[(f32, &str, Act)]| { let mut e = col().children(v.iter().map(|(x, k, a)| { let mut b = el().key(*k).label(*k).on_press(*a); b.rect = [*x, 0.0, 72.0, 36.0]; b })); e.rect = [0.0, 0.0, 500.0, 340.0]; e };
        let found = page(&[(173.0, "取消", Act::Leave), (255.0, "安装", Act::Main)]);
        let work = page(&[(214.0, "取消", Act::Leave)]);
        let at = |old: &El, new: &El, ms: u64, x: f32| Turn { page: old.clone(), since: Instant::now() - std::time::Duration::from_millis(ms), found: false, hot: String::new() }.press(new, x, 9.0).map(|p| p.act);
        for ms in [0, 60, 200] {
            // The second half of a double click on 安装 doesn't end up on 取消, which comes at the same place.
            assert_eq!(at(&found, &work, ms, 270.0), Some(Act::Main));
            assert_eq!(at(&found, &work, ms, 230.0), Some(Act::Leave));
        }
        // Nor does it if 安装 can't be pressed any more, as the password is being asked for.
        let mut asking = found.clone(); asking.kids[1].action = None;
        for ms in [0, 60, 200] { assert_eq!((at(&asking, &work, ms, 270.0), at(&asking, &work, ms, 230.0)), (None, Some(Act::Leave))); }
        // One that can't be seen yet isn't pressed, but it is as soon as it comes.
        assert_eq!(at(&work, &found, 20, 300.0), None);
        assert_eq!(at(&work, &found, 200, 300.0), Some(Act::Main));
        let p = press(&found, 270.0, 9.0).unwrap();
        assert!(p.is_on(255.0, 0.0) && !p.is_on(254.0, 0.0) && !p.is_on(327.0, 9.0));
    }
}
