//! The signs on buttons and in menus, as the design has them: lines on an area of 24 by 24, written as SVG does.

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Sign { /** A package without an icon. */ Cube, Flame, /** What's installed. */ Has, Chat, Browser, Office, Media, Create, Code, Game, Tool, /** The menu's three dots. */ More, Find, Ups, Grid, Rows, Close, Below, Beside, Open, Get, Info, Remove, Renew, Copy, Web, File, Set, Sort, Tick, Mark, Side }
impl Sign {
    fn lines(self) -> &'static str {
        match self {
            Sign::Cube => "M12 3l8 4.5v9L12 21l-8-4.5v-9zM4 7.5l8 4.5 8-4.5M12 12v9",
            Sign::Flame => "M12 3c.5 3.5 5.5 5.5 5.5 11a5.5 5.5 0 0 1-11 0c0-2 1-3.5 2-4.5.5 1.5 1.2 2 2 2.3C10 8.5 10.5 5.5 12 3z",
            Sign::Has => "M8.5 4h7a4.5 4.5 0 0 1 4.5 4.5v7a4.5 4.5 0 0 1 -4.5 4.5h-7a4.5 4.5 0 0 1 -4.5 -4.5v-7a4.5 4.5 0 0 1 4.5 -4.5zM8.5 12l2.5 2.5 4.5-5",
            Sign::Chat => "M4 6.5A2.5 2.5 0 0 1 6.5 4h11A2.5 2.5 0 0 1 20 6.5v7a2.5 2.5 0 0 1-2.5 2.5H11l-4.5 4V16A2.5 2.5 0 0 1 4 13.5z",
            Sign::Browser => "M3.5 12a8.5 8.5 0 1 0 17 0a8.5 8.5 0 1 0 -17 0zM3.5 12h17M12 3.5c5 5 5 12 0 17c-5-5-5-12 0-17",
            Sign::Office => "M6 3.5h8l4.5 4.5v12.5H6zM14 3.5V8h4.5M9 12.5h6M9 16h6",
            Sign::Media => "M9 17.5V6l10-2v11.5M4 17.5a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0 -5 0zM14 15.5a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0 -5 0z",
            Sign::Create => "M4 20l1-4.5L16 4.5l3.5 3.5L8.5 19zM13.5 7l3.5 3.5",
            Sign::Code => "M8.5 7L3.5 12l5 5M15.5 7l5 5-5 5",
            Sign::Game => "M7 8h10a4 4 0 0 1 4 4.5c0 3-1 5-2.5 5s-2-2.5-3.5-2.5H9c-1.5 0-2 2.5-3.5 2.5S3 15.5 3 12.5A4 4 0 0 1 7 8zM8 10.5v3M6.5 12h3M16 12h.01",
            Sign::Tool => "M14.5 6.5a4 4 0 0 1 5-1l-2.5 2.5 1 2 2 .5 1-2a4 4 0 0 1-5.5 4L8 20a2 2 0 0 1-3-3l7.5-7.5a4 4 0 0 1 2-3z",
            Sign::More => "M12 5.5v.01M12 12v.01M12 18.5v.01",
            Sign::Find => "M4.5 11a6.5 6.5 0 1 0 13 0a6.5 6.5 0 1 0 -13 0zM16 16l4.5 4.5",
            Sign::Ups => "M3.5 12a8.5 8.5 0 1 0 17 0a8.5 8.5 0 1 0 -17 0zM12 16.5v-8.5M8.5 11.3L12 7.8l3.5 3.5",
            Sign::Grid => "M6 4h3a2 2 0 0 1 2 2v3a2 2 0 0 1 -2 2h-3a2 2 0 0 1 -2 -2v-3a2 2 0 0 1 2 -2zM15 4h3a2 2 0 0 1 2 2v3a2 2 0 0 1 -2 2h-3a2 2 0 0 1 -2 -2v-3a2 2 0 0 1 2 -2zM6 13h3a2 2 0 0 1 2 2v3a2 2 0 0 1 -2 2h-3a2 2 0 0 1 -2 -2v-3a2 2 0 0 1 2 -2zM15 13h3a2 2 0 0 1 2 2v3a2 2 0 0 1 -2 2h-3a2 2 0 0 1 -2 -2v-3a2 2 0 0 1 2 -2z",
            Sign::Rows => "M9 6h11M9 12h11M9 18h11M4.5 6h.01M4.5 12h.01M4.5 18h.01",
            Sign::Close => "M7 7l10 10M17 7L7 17",
            Sign::Below => "M7 10l5 5 5-5",
            Sign::Beside => "M9.5 6l6 6-6 6",
            Sign::Open => "M9 5l10 7-10 7z",
            Sign::Get => "M12 4v11M7.5 11l4.5 4.5 4.5-4.5M5 19.5h14",
            Sign::Info => "M3.5 12a8.5 8.5 0 1 0 17 0a8.5 8.5 0 1 0 -17 0zM12 11v5M12 8v.01",
            Sign::Remove => "M5 7h14M9.5 7V4.5h5V7M7 7l1 13h8l1-13",
            Sign::Renew => "M19.5 12a7.5 7.5 0 1 1-2.3-5.4M19.5 3.5v4h-4",
            Sign::Copy => "M11 8.5h6a2.5 2.5 0 0 1 2.5 2.5v6a2.5 2.5 0 0 1 -2.5 2.5h-6a2.5 2.5 0 0 1 -2.5 -2.5v-6a2.5 2.5 0 0 1 2.5 -2.5zM15.5 8.5V7A2.5 2.5 0 0 0 13 4.5H7A2.5 2.5 0 0 0 4.5 7v6A2.5 2.5 0 0 0 7 15.5h1.5",
            Sign::Web => "M3.5 12a8.5 8.5 0 1 0 17 0a8.5 8.5 0 1 0 -17 0zM3.5 12h17M12 3.5c5 5 5 12 0 17c-5-5-5-12 0-17",
            Sign::File => "M3.5 18V6.5A1.5 1.5 0 0 1 5 5h4l2 2.5h8A1.5 1.5 0 0 1 20.5 9v9a1.5 1.5 0 0 1-1.5 1.5H5A1.5 1.5 0 0 1 3.5 18z",
            Sign::Set => "M5 7h8M17 7h2M5 17h2M11 17h8M13 7a2 2 0 1 0 4 0a2 2 0 1 0 -4 0zM7 17a2 2 0 1 0 4 0a2 2 0 1 0 -4 0z",
            Sign::Sort => "M5 7h9M5 12h6.5M5 17h4M17 5.5v13M13.5 15l3.5 3.5 3.5-3.5",
            Sign::Tick => "M5 12.5l4.5 4.5L19 7.5",
            Sign::Mark => "M8.5 4.5h7a4 4 0 0 1 4 4v7a4 4 0 0 1 -4 4h-7a4 4 0 0 1 -4 -4v-7a4 4 0 0 1 4 -4zM8.5 12l2.5 2.5 4.5-5",
            Sign::Side => "M6.5 5h11a3 3 0 0 1 3 3v8a3 3 0 0 1 -3 3h-11a3 3 0 0 1 -3 -3v-8a3 3 0 0 1 3 -3zM9.5 5v14",
        }
    }
    /// `px` pixels across. `width` is that of its lines in the area's units, or 0 for the usual one.
    pub fn draw(self, id: u32, px: u32, width: f32) -> bowu_ui::paint::Pixels {
        let width = if width > 0.0 { width } else if self == Sign::More { DOTS } else { LINE };
        let v = bowu_ui::widgets::path(self.lines());
        bowu_ui::widgets::symbol(id, px, 24.0, &v.iter().map(|l| (&l[..], width)).collect::<Vec<_>>())
    }
}
const LINE: f32 = 1.8;
const DOTS: f32 = 3.2;
/// Those of our eight kinds of programs.
pub const KINDS: [Sign; 8] = [Sign::Chat, Sign::Browser, Sign::Office, Sign::Media, Sign::Create, Sign::Code, Sign::Game, Sign::Tool];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn they_stay_within_their_area() {
        for s in [Sign::Cube, Sign::Flame, Sign::Has, Sign::More, Sign::Find, Sign::Ups, Sign::Grid, Sign::Rows, Sign::Close, Sign::Below, Sign::Beside, Sign::Open, Sign::Get, Sign::Info, Sign::Remove, Sign::Renew, Sign::Copy, Sign::Web, Sign::File, Sign::Set, Sign::Sort, Sign::Tick, Sign::Mark, Sign::Side].into_iter().chain(KINDS) {
            let v = bowu_ui::widgets::path(s.lines());
            assert!(!v.is_empty() && v.iter().flatten().flatten().all(|c| (2.0..=22.0).contains(c)), "{s:?}: {v:?}");
            // Everything in it was understood.
            assert!(v.len() >= s.lines().matches('M').count(), "{s:?}");
            assert!(s.draw(1, 36, 0.0).data.iter().any(|b| *b == 255));
        }
    }
}
