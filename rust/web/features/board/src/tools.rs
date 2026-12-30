//! What a board and its cards need only once somebody changes or filters
//! something. It is a part of the client of its own, so that a card can be read
//! without waiting for it.
use crate::{
    card::Whole,
    checklist::ItemDialog,
    comments::{EditDialog, look_for},
    facts::{GithubDialog, LabelsDialog, PeopleDialog},
    filter::FilterDialog,
    model::Open,
    words::{LineForm, NotesForm},
};
use aulora_api::{
    Id,
    board::{Card, ChecklistItem, Comment, Label},
};
use aulora_client_board::{Change, Filter, Writing};
use aulora_web_shell::{Part, Shell, on_first_use, piece};
use leptos::{html::Textarea, prelude::*};
use std::collections::BTreeSet;

#[derive(Clone)]
pub enum Tool {
    /// A new title, in place of a button.
    Title {
        whole: Whole,
        now: Memo<Option<String>>,
        close: Callback<()>,
    },
    /// The description, while it is written.
    Notes {
        whole: Whole,
        writing: RwSignal<Option<Writing>>,
        /// What is on its way.
        sent: RwSignal<Option<String>>,
        notes: Memo<String>,
        may: Memo<bool>,
        node: NodeRef<Textarea>,
    },
    /// A line of the checklist.
    Item {
        whole: Whole,
        items: Memo<Vec<ChecklistItem>>,
        changing: RwSignal<Option<String>>,
        open: RwSignal<bool>,
    },
    People {
        whole: Whole,
        on_it: Memo<Vec<Id>>,
        open: RwSignal<bool>,
    },
    Labels {
        whole: Whole,
        on_it: Memo<Vec<String>>,
        all: Memo<Vec<Label>>,
        open: RwSignal<bool>,
    },
    /// Something from GitHub to link.
    Github { whole: Whole, open: RwSignal<bool> },
    Comment {
        whole: Whole,
        editing: RwSignal<Option<Comment>>,
        open: RwSignal<bool>,
    },
    /// People to mention in a comment.
    Names {
        shell: Shell,
        asked: RwSignal<Option<String>>,
        found: RwSignal<BTreeSet<Id>>,
    },
    Filter {
        board: Open,
        filter: RwSignal<Filter>,
        open: RwSignal<bool>,
    },
}

/// Draws a form in its place. Until it is here, it says so there.
pub fn form(board: Open, tool: Tool) -> AnyView {
    // The context is only for what is in here.
    (move || {
        provide_context(tool.clone());
        piece(board.shell, board.tools, "stack")
    })
    .into_any()
}

/// Draws a dialog from the first time that it is `open`.
pub fn dialog(board: Open, open: RwSignal<bool>, tool: Tool) -> AnyView {
    let needs = move || provide_context(tool.clone());
    on_first_use(board.shell, board.tools, vec![open], Box::new(needs))
}

/// What the part draws: the tool that is in the context. `picker` is the part for choosing
/// something from GitHub.
pub fn tools(picker: Part) -> AnyView {
    let Some(tool) = use_context::<Tool>() else {
        return ().into_any();
    };
    match tool {
        Tool::Title { whole, now, close } => {
            let change = Callback::new(Change::Title);
            let at = ("title".to_owned(), "Title of");
            let title = |card: &Card| Some(card.summary.title.clone());
            let held = Signal::derive(move || whole.held(title));
            view! { <LineForm whole label="Title" at now held change close /> }.into_any()
        }
        Tool::Notes {
            whole,
            writing,
            sent,
            notes,
            may,
            node,
        } => view! { <NotesForm whole writing sent notes may node /> }.into_any(),
        Tool::Item {
            whole,
            items,
            changing,
            open,
        } => view! { <ItemDialog whole items changing open /> }.into_any(),
        Tool::People { whole, on_it, open } => {
            view! { <PeopleDialog whole on_it open /> }.into_any()
        }
        Tool::Labels {
            whole,
            on_it,
            all,
            open,
        } => view! { <LabelsDialog whole on_it all open /> }.into_any(),
        Tool::Github { whole, open } => view! { <GithubDialog whole open picker /> }.into_any(),
        Tool::Comment {
            whole,
            editing,
            open,
        } => view! { <EditDialog whole editing open /> }.into_any(),
        Tool::Names {
            shell,
            asked,
            found,
        } => {
            look_for(shell, asked, found);
            ().into_any()
        }
        Tool::Filter {
            board,
            filter,
            open,
        } => view! { <FilterDialog board filter open /> }.into_any(),
    }
}
