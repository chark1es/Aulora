//! What didn't get in: words of this person that have no place on the board any more, or that
//! the server refused. It stands there until they have decided about each of them.

use aulora_api::Id;
use aulora_boards::{Stray, StrayKey};
use aulora_client_chat::seen::Seen;
use aulora_ui_gpui::kit::{self, Kind};
use gpui::{App, ClipboardItem, Div, div, prelude::*};

use crate::desk::{Desk, col, row};

/// Of a whole board, or only of one card on it. Nothing if there is nothing.
pub(crate) fn strays(desk: &Desk, board: &Id, card: Option<&Id>, cx: &App) -> Option<Div> {
    let boards = desk.boards(cx)?;
    let mut all = boards.strays(board);
    if let Some(card) = card {
        all.retain(|stray| matches!(&stray.key, StrayKey::Card(own, _) if own == card));
    }
    if all.is_empty() {
        return None;
    }
    let colors = desk.colors(cx);
    let now = desk.now(cx);
    let arranges = boards.may(board, now, |rights| rights.arrange()).is_ok();
    let columns = boards.board(board).and_then(|open| open.board());
    let columns: Vec<(String, String)> = columns
        .filter(|_| arranges)
        .into_iter()
        .flat_map(|board| &board.columns)
        .map(|column| (column.id.clone(), column.name.clone()))
        .collect();
    let shown = all
        .into_iter()
        .enumerate()
        .map(|(at, stray)| one(desk, board, at, stray, &columns, cx));
    let shown: Vec<Div> = shown.collect();
    Some(
        col()
            .flex_none()
            .w_full()
            .gap_2()
            .p_4()
            .border_b_1()
            .border_color(kit::color(colors.border))
            .child(kit::section(desk.id("strays"), "What didn’t get in"))
            .child(
                div()
                    .id(desk.id("strays.all"))
                    .max_h(kit::space(64))
                    .overflow_y_scroll()
                    .child(col().w_full().gap_4().children(shown)),
            ),
    )
}

fn one(
    desk: &Desk,
    board: &Id,
    at: usize,
    stray: Stray,
    columns: &[(String, String)],
    cx: &App,
) -> Div {
    let colors = desk.colors(cx);
    let id = |part: &str| desk.id(&format!("stray.{part}.{at}"));
    let Stray {
        key,
        what,
        text,
        why,
        is_card,
        again,
    } = stray;
    let button = |part: &str, words: String| {
        kit::button(colors, id(part), words.clone(), Kind::Other, true)
            .aria_label(format!("{words}: {what}"))
    };
    let columns = columns.iter().filter(|_| is_card);
    let puts = columns.map(|(column, name)| {
        let (desk, board) = (desk.clone(), board.clone());
        let (key, column) = (key.clone(), column.clone());
        button(&format!("put.{column}"), format!("Put into {name}")).on_click(move |_, _, cx| {
            desk.with(cx, |boards, now| {
                boards.put_stray(&board, &key, &column, now)
            });
        })
    });
    let puts: Vec<_> = puts.collect();
    let again = again.map(|number| {
        let desk = desk.clone();
        button("again", "Try again".to_owned()).on_click(move |_, _, cx| {
            desk.with(cx, |boards, now| boards.send_again(number, now));
        })
    });
    let (own, words) = (desk.clone(), text.clone());
    let copy = button("copy", "Copy".to_owned()).on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(words.clone()));
        own.host.announce("Copied", cx);
    });
    let (own, place, seen) = (desk.clone(), board.clone(), Seen::of(&text));
    let drop = button("drop", "Throw it away".to_owned()).on_click(move |_, _, cx| {
        own.with(cx, |boards, now| boards.drop_stray(&place, &key, seen, now));
    });
    col()
        .w_full()
        .gap_1()
        .child(kit::status(
            colors,
            id("why"),
            format!("{what}: {why}"),
            true,
        ))
        .child(kit::paragraph(id("text"), text))
        .child(
            row()
                .flex_wrap()
                .gap_2()
                .children(puts)
                .children(again)
                .child(copy)
                .child(drop),
        )
}
