use aulora_web_client::Route;

/// How many views stay mounted, with the one on screen.
pub const KEPT_VIEWS: usize = 5;

/// The views that stay mounted. Moving an element in the page loses its scroll
/// position, so a view keeps its place while it exists. Showing and trimming
/// are two steps for the same reason: Leptos moves the elements between a
/// removed and an added one if both change at once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    views: Vec<(Route, u64)>,
    clock: u64,
}

impl Kept {
    /// Shows a view, mounting it if needed.
    pub fn show(&mut self, view: Route) {
        self.clock += 1;
        match self.views.iter_mut().find(|(v, _)| *v == view) {
            Some((_, used)) => *used = self.clock,
            None => self.views.push((view, self.clock)),
        }
    }

    pub fn too_many(&self) -> bool {
        self.views.len() > KEPT_VIEWS
    }

    /// Drops the least recent views. Don't call it while something is unsaved,
    /// because it could be in one of them.
    pub fn trim(&mut self) {
        while self.too_many() {
            let oldest = self.views.iter().map(|(_, used)| *used).min();
            self.views.retain(|(_, used)| Some(*used) != oldest);
        }
    }

    pub fn views(&self) -> impl Iterator<Item = &Route> {
        self.views.iter().map(|(view, _)| view)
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
        kept.trim();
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
    fn nothing_goes_until_it_is_trimmed() {
        let mut kept = Kept::default();
        for n in 0..=KEPT_VIEWS {
            kept.show(route(n));
        }
        assert_eq!(kept.views().count(), KEPT_VIEWS + 1);
        kept.show(route(0));
        kept.trim();
        assert_eq!(kept.views().count(), KEPT_VIEWS);
        assert_eq!(paths(&kept)[0], "/notes/n0");
        kept.clear();
        assert_eq!(kept.views().count(), 0);
    }
}
