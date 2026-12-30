//! Reads from GitHub, page by page.
use aulora_api::{
    Failure,
    github::{Fetch, Page},
};
use aulora_client_connections::github::{Named, Pages};
use aulora_web_connections::hides;
use aulora_web_shell::Shell;
use aulora_web_ui::Show;
use leptos::{prelude::*, task::spawn_local};

pub async fn get<F: Fetch>(shell: Shell, fetch: &F) -> Result<F::Output, Failure> {
    shell.http().call(F::PATH, fetch).await
}

/// One list of a view.
pub struct List<T: Send + Sync + 'static> {
    pub pages: RwSignal<Pages<T>>,
    pub busy: RwSignal<bool>,
    pub problem: RwSignal<Option<String>>,
    /// The page of the last question, or the first one if nothing is here any more.
    asked: StoredValue<u32>,
}

impl<T: Send + Sync + 'static> Clone for List<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Send + Sync + 'static> Copy for List<T> {}

impl<T: Named + Clone + Send + Sync + 'static> List<T> {
    pub fn new() -> Self {
        Self {
            pages: RwSignal::new(Pages::default()),
            busy: RwSignal::new(false),
            problem: RwSignal::new(None),
            asked: StoredValue::new(1),
        }
    }

    pub fn items(self) -> Vec<T> {
        self.pages.with(|pages| pages.items().to_vec())
    }

    /// Whether [`Self::next`] has a page.
    pub fn has_more(self) -> bool {
        self.problem.with(Option::is_some) || self.pages.with(|pages| pages.next().is_some())
    }

    /// The page to ask for with the next click: the one that didn't come, or the one after those
    /// that are here.
    pub fn next(self) -> Option<u32> {
        if self.problem.with_untracked(Option::is_some) {
            return Some(self.asked.get_value());
        }
        self.pages.with_untracked(Pages::next)
    }

    pub fn is_empty(self) -> bool {
        self.pages.with(Pages::is_empty)
    }

    /// Reads this page. Page 1 begins anew.
    pub fn load<F: Fetch<Output = Page<T>>>(self, shell: Shell, page: u32, fetch: F) {
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        self.problem.set(None);
        self.asked.set_value(page);
        spawn_local(async move {
            let found = get(shell, &fetch).await;
            // Its view can be gone by now.
            if self.busy.try_set(false).is_some() {
                return;
            }
            match found {
                Ok(found) => self.pages.update(|pages| {
                    pages.take(page, found);
                }),
                Err(failure) => {
                    if hides(&failure) {
                        self.pages.set(Pages::default());
                        self.asked.set_value(1);
                    }
                    self.problem.set(Some(failure.message));
                }
            }
        });
    }
}

/// Under a list: why it stopped, and more of it.
pub fn foot(
    busy: RwSignal<bool>,
    problem: RwSignal<Option<String>>,
    more: Signal<bool>,
    load: impl Fn() + Copy + Send + Sync + 'static,
) -> AnyView {
    let words = move || {
        if busy.get() {
            "Loading…"
        } else if problem.with(Option::is_some) {
            "Try again"
        } else {
            "Show more"
        }
    };
    view! {
        <p class="problem" role="alert">
            {move || problem.get()}
        </p>
        <Show when=move || more.get()>
            <p>
                <button
                    class="button"
                    type="button"
                    disabled=move || busy.get()
                    on:click=move |_| load()
                >
                    {words}
                </button>
            </p>
        </Show>
    }
    .into_any()
}
