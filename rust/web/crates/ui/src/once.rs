//! `<Show>` and `<For>` with one piece of code for all of their uses. Those of
//! Leptos are written again for each condition and each kind of item, which was
//! a large part of what a feature weighs. Import these, and they take the place
//! of the ones in the prelude.
use leptos::{
    children::{ChildrenFn, ViewFn},
    either::Either,
    prelude::*,
};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
};

/// Draws its children while the condition holds, and otherwise `fallback`.
#[component(transparent)]
pub fn Show<W>(children: ChildrenFn, when: W, #[prop(optional, into)] fallback: ViewFn) -> AnyView
where
    W: Fn() -> bool + Send + Sync + 'static,
{
    show(children, Arc::new(when), fallback)
}

fn show(
    children: ChildrenFn,
    when: Arc<dyn Fn() -> bool + Send + Sync>,
    fallback: ViewFn,
) -> AnyView {
    let on = ArcMemo::new(move |_| when());
    (move || {
        if on.get() {
            Either::Left(children())
        } else {
            Either::Right(fallback.run())
        }
    })
    .into_any()
}

struct Item {
    key: u64,
    draw: Box<dyn FnOnce() -> AnyView + Send>,
}

/// Draws each item once, and keeps its view as long as its key is in the list.
#[component(transparent)]
pub fn For<IF, I, T, EF, N, KF, K>(each: IF, key: KF, children: EF) -> AnyView
where
    IF: Fn() -> I + Send + 'static,
    I: IntoIterator<Item = T>,
    EF: Fn(T) -> N + Send + Clone + 'static,
    N: IntoView + 'static,
    KF: Fn(&T) -> K + Send + 'static,
    K: Hash,
    T: Send + 'static,
{
    list(Box::new(move || {
        let item = |item: T| {
            let mut hasher = DefaultHasher::new();
            key(&item).hash(&mut hasher);
            let children = children.clone();
            Item {
                key: hasher.finish(),
                draw: Box::new(move || children(item).into_any()),
            }
        };
        each().into_iter().map(item).collect()
    }))
}

fn list(each: Box<dyn Fn() -> Vec<Item> + Send>) -> AnyView {
    // Its own props: the component above has some of the same name.
    leptos::prelude::For(leptos::prelude::ForProps {
        each,
        key: |item: &Item| item.key,
        children: |item: Item| (item.draw)(),
    })
    .into_any()
}
