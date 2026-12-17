//! A committed draft belongs to a server and conversation. Keep native
//! preedit, selection and the input handler local to each view.
use super::*;
pub(super) type DraftKey = (usize, Tab);
pub(super) struct Editor {
    pub draft: DraftKey,
    pub field: Entity<input::TextInput>,
    _subscription: Subscription,
}
impl Shell {
    pub(super) fn prepare_editor(&mut self, tab: Tab, route: Tab, cx: &mut Context<Self>) {
        if feature(route) != DESIGN || route == INBOX {
            return;
        }
        let draft = (self.server, route);
        if self.editors.get(&tab).is_some_and(|e| e.draft == draft) {
            return;
        }
        let field = if tab == DESIGN && route == DESIGN {
            self.input.clone()
        } else {
            let field = input::input(cx, "Message");
            let prefix = if matches!(route, THEO | Tab(15..=17)) {
                "Message "
            } else {
                "Message #"
            };
            field.update(cx, |f, _| {
                f.placeholder = format!("{prefix}{}", navigation::title(route)).into()
            });
            field
        };
        let value = self.drafts.get(&draft).cloned().unwrap_or_default();
        field.update(cx, |f, cx| f.restore(value, cx));
        let subscription = cx.observe(&field, move |this, field, cx| {
            let input = field.read(cx);
            if input.marked_range.is_some() || this.drafts.get(&draft) == Some(&input.content) {
                return;
            }
            let value = input.content.clone();
            this.drafts.insert(draft, value.clone());
            for editor in this
                .editors
                .values()
                .filter(|e| e.draft == draft && e.field != field)
            {
                editor
                    .field
                    .update(cx, |f, cx| f.restore(value.clone(), cx));
            }
            cx.notify()
        });
        self.editors.insert(
            tab,
            Editor {
                draft,
                field,
                _subscription: subscription,
            },
        );
    }
    pub(super) fn editor(&self, tab: Tab) -> &Entity<input::TextInput> {
        self.editors.get(&tab).map_or(&self.input, |e| &e.field)
    }
}
