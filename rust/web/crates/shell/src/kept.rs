use aulora_web_client::Route;

/// How many views stay mounted, with the one on screen.
pub const KEPT_VIEWS: usize = 5;

/// The views that stay mounted. Moving an element in the page loses its scroll
/// position, so a view keeps its place while it exists. Showing and trimming
/// are two steps for the same reason: Leptos moves the elements between a
/// removed and an added one if both change at once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    views: Vec<Mounted>,
    clock: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Mounted {
    view: Route,
    /// Of this view for as long as it stays. The next one at the same address has another.
    number: u64,
    /// When it was shown last.
    used: u64,
}

impl Kept {
    /// Shows a view, mounting it if needed.
    pub fn show(&mut self, view: Route) {
        self.clock += 1;
        let clock = self.clock;
        match self.views.iter_mut().find(|own| own.view == view) {
            Some(own) => own.used = clock,
            None => self.views.push(Mounted {
                view,
                number: clock,
                used: clock,
            }),
        }
    }

    pub fn number(&self, view: &Route) -> Option<u64> {
        let own = self.views.iter().find(|own| own.view == *view);
        own.map(|own| own.number)
    }

    pub fn too_many(&self) -> bool {
        self.views.len() > KEPT_VIEWS
    }

    /// Drops the least recent views, but never the last one, nor those with a number in `held`:
    /// something in them isn't saved. They count, so the others give way to them.
    pub fn trim(&mut self, held: &[u64]) {
        while self.too_many() {
            let goes = |own: &&Mounted| own.used != self.clock && !held.contains(&own.number);
            let oldest = self.views.iter().filter(goes).map(|own| own.used);
            let Some(oldest) = oldest.min() else { return };
            self.views.retain(|own| own.used != oldest);
        }
    }

    pub fn views(&self) -> impl Iterator<Item = &Route> {
        self.views.iter().map(|own| &own.view)
    }

    pub fn clear(&mut self) {
        self.views.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(n: usize) -> Route {
        Route::parse(&format!("/notes/n{n}")).unwrap()
    }
    fn paths(kept: &Kept) -> Vec<String> {
        kept.views().map(ToString::to_string).collect()
    }

    #[test]
    fn the_least_recent_view_goes_and_the_rest_keep_their_order() {
        let mut kept = Kept::default();
        for n in 1..=KEPT_VIEWS {
            kept.show(route(n));
        }
        kept.show(route(1));
        assert!(!kept.too_many());
        kept.show(route(9));
        assert!(kept.too_many());
        kept.trim(&[]);
        let left = [
            "/notes/n1",
            "/notes/n3",
            "/notes/n4",
            "/notes/n5",
            "/notes/n9",
        ];
        assert_eq!(paths(&kept), left);
    }

    #[test]
    fn only_views_with_something_unsaved_stay_longer() {
        let mut kept = Kept::default();
        for n in 1..=20 {
            kept.show(route(n));
            let held: Vec<u64> = kept.number(&route(2)).into_iter().collect();
            kept.trim(&held);
            assert!(kept.views().count() <= KEPT_VIEWS);
        }
        let left = ["2", "17", "18", "19", "20"].map(|n| format!("/notes/n{n}"));
        assert_eq!(paths(&kept), left);
        // It is saved now.
        kept.show(route(21));
        kept.trim(&[]);
        assert!(!paths(&kept).contains(&"/notes/n2".into()));
        // More of them than may stay, and the one on screen stays too.
        for n in 30..41 {
            kept.show(route(n));
            let held = (30..40).filter_map(|n| kept.number(&route(n)));
            let held: Vec<u64> = held.collect();
            kept.trim(&held);
        }
        assert_eq!(kept.views().count(), 11);
        kept.trim(&[]);
        assert_eq!(kept.views().count(), KEPT_VIEWS);
    }

    #[test]
    fn nothing_goes_until_it_is_trimmed() {
        let mut kept = Kept::default();
        for n in 0..=KEPT_VIEWS {
            kept.show(route(n));
        }
        assert_eq!(kept.views().count(), KEPT_VIEWS + 1);
        kept.show(route(0));
        kept.trim(&[]);
        assert_eq!(kept.views().count(), KEPT_VIEWS);
        assert_eq!(paths(&kept)[0], "/notes/n0");
        kept.clear();
        assert_eq!(kept.views().count(), 0);
    }
}
