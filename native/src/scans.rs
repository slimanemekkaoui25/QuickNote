//! The pages of a document as they are: asked for one at a time, the ones in view first, and let go
//! of when they are far. A page takes 4 MB.

use std::collections::HashMap;

use cpui::Bitmap;

use crate::api::{Ask, Trouble, Wanted};

/// How many pages on each side of those in view are kept.
const NEAR: u32 = 2;

#[derive(Default)]
pub struct Scans {
    document: String,
    width: u32,
    held: HashMap<u32, Result<Bitmap, Trouble>>,
    asked: Option<Wanted>,
    /// How tall a page is for its width, as the last one seen: the others are often the same.
    shape: Option<f32>,
}

impl Scans {
    /// Says which pages are in view and how wide they are, in dots. Returns the next one to ask for.
    /// `turned` is how far each was turned to be read.
    pub fn look(
        &mut self,
        document: &str,
        width: f32,
        shown: std::ops::RangeInclusive<u32>,
        last: u32,
        turned: impl Fn(u32) -> i32,
    ) -> Option<Ask> {
        let width = width.round() as u32;
        if self.document != document || self.width != width {
            let shape = self.shape.filter(|_| self.document == document);
            *self = Scans { document: document.into(), width, shape, ..Scans::default() };
        }
        let near = shown.start().saturating_sub(NEAR)..=shown.end() + NEAR;
        self.held.retain(|page, _| near.contains(page));
        if self.asked.is_some() {
            return None;
        }
        let next = [shown.end() + 1, shown.start().saturating_sub(1)];
        let page = shown.chain(next).find(|page| {
            (1..=last).contains(page) && !self.held.contains_key(page) //
        })?;
        let wanted = Wanted { document: document.into(), page, width, turned: turned(page) };
        self.asked = Some(wanted.clone());
        Some(Ask::Picture(wanted))
    }

    pub fn got(&mut self, wanted: &Wanted, answer: Result<Bitmap, Trouble>) {
        if self.asked.as_ref() != Some(wanted) {
            return;
        }
        self.asked = None;
        if let Ok(picture) = &answer {
            let (w, h) = picture.size();
            self.shape = Some(h as f32 / w as f32);
        }
        self.held.insert(wanted.page, answer);
    }

    /// Forgets a page that could not be had, to ask for it again.
    pub fn again(&mut self, page: u32) {
        self.held.remove(&page);
    }

    /// Nothing until it came.
    pub fn page(&self, page: u32) -> Option<&Result<Bitmap, Trouble>> {
        self.held.get(&page)
    }

    /// How tall a page is for its width: its own, or what can be expected.
    pub fn shape(&self, page: u32) -> f32 {
        let own = self.held.get(&page).and_then(|held| held.as_ref().ok()).map(Bitmap::size);
        own.map(|(w, h)| h as f32 / w as f32).or(self.shape).unwrap_or(std::f32::consts::SQRT_2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(scans: &mut Scans, shown: std::ops::RangeInclusive<u32>) -> Option<u32> {
        scans.look("d", 800.0, shown, 9, |_| 0).map(|ask| {
            let Ask::Picture(wanted) = ask else { panic!("{ask:?}") };
            let picture = Bitmap::from_rgba(1, 2, vec![255; 8]).unwrap();
            scans.got(&wanted, Ok(picture));
            wanted.page
        })
    }

    #[test]
    fn pages_come_in_the_order_they_are_wanted() {
        let mut scans = Scans::default();
        let asked: Vec<_> = (0..6).filter_map(|_| page(&mut scans, 3..=4)).collect();
        assert_eq!(asked, [3, 4, 5, 2], "those in view, then the next and the one before");
        assert_eq!(scans.shape(9), 2.0, "expected like the others");
        // Far from there, they are let go of.
        assert_eq!(page(&mut scans, 9..=9), Some(9));
        assert!(scans.page(3).is_none() && scans.page(9).is_some());
    }

    #[test]
    fn one_at_a_time_and_only_for_this_width() {
        let mut scans = Scans::default();
        let Some(Ask::Picture(first)) = scans.look("d", 800.0, 1..=1, 1, |_| 90) else { panic!() };
        assert_eq!((first.page, first.turned), (1, 90));
        assert_eq!(scans.look("d", 800.0, 1..=1, 1, |_| 90), None);
        // The window grew meanwhile: what comes for the former width is not wanted any more.
        assert!(scans.look("d", 900.0, 1..=1, 1, |_| 90).is_some());
        scans.got(&first, Err(Trouble::default()));
        assert!(scans.page(1).is_none());
    }
}
