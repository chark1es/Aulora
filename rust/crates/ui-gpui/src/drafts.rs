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
    fn editor_field(
        &self,
        tab: Tab,
        route: Tab,
        cx: &mut Context<Self>,
    ) -> Entity<input::TextInput> {
        if tab == DESIGN && route == DESIGN {
            self.input.clone()
        } else {
            let field = input::input(cx, "Message");
            let prefix = if matches!(route, THEO | Tab(15..=17)) {
                "Message "
            } else {
                "Message #"
            };
            field.update(cx, |f, _| {
                f.id = chat::view_id(tab, "composer");
                f.placeholder = format!("{prefix}{}", navigation::title(route)).into()
            });
            field
        }
    }
    pub(super) fn prepare_editor(&mut self, tab: Tab, route: Tab, cx: &mut Context<Self>) {
        if feature(route) != DESIGN || route == INBOX {
            return;
        }
        if route == DESIGN && !self.views.timelines.contains_key(&tab) {
            let mut timeline = chat::Timeline::new(tab, &self.messages, cx);
            if self.live.is_some() {
                for (index, row) in timeline.rows.iter_mut().enumerate() {
                    row.label = self.delivery_label(index);
                }
            }
            self.views.timelines.insert(tab, timeline);
        }
        let draft = (self.server, route);
        if self
            .views
            .editors
            .get(&tab)
            .is_some_and(|e| e.draft == draft)
        {
            return;
        }
        let field = self.editor_field(tab, route, cx);
        let value = self.views.drafts.get(&draft).cloned().unwrap_or_default();
        field.update(cx, |f, cx| f.restore(value, cx));
        let subscription = cx.observe(&field, move |this, field, cx| {
            this.sync_draft(field, draft, cx)
        });
        self.views.editors.insert(
            tab,
            Editor {
                draft,
                field,
                _subscription: subscription,
            },
        );
    }
    pub(super) fn purge_design(&mut self, cx: &mut Context<Self>) {
        // The synthetic Design stream is shared by all fixture server views.
        self.views.drafts.retain(|(_, route), _| *route != DESIGN);
        for field in self
            .views
            .editors
            .values()
            .filter(|e| e.draft.1 == DESIGN)
            .map(|e| &e.field)
            .chain(std::iter::once(&self.input))
        {
            field.update(cx, |f, cx| {
                f.marked_range = None;
                f.restore("".into(), cx);
            });
        }
    }
    fn sync_draft(
        &mut self,
        field: Entity<input::TextInput>,
        draft: DraftKey,
        cx: &mut Context<Self>,
    ) {
        if draft.1 == DESIGN && self.live_denied() {
            return;
        }
        let input = field.read(cx);
        if input.marked_range.is_some() || self.views.drafts.get(&draft) == Some(&input.content) {
            return;
        }
        let value = input.content.clone();
        self.views.drafts.insert(draft, value.clone());
        for editor in self
            .views
            .editors
            .values()
            .filter(|e| e.draft == draft && e.field != field)
        {
            editor
                .field
                .update(cx, |f, cx| f.restore(value.clone(), cx));
        }
        cx.notify()
    }
    pub(super) fn editor(&self, tab: Tab) -> &Entity<input::TextInput> {
        self.views
            .editors
            .get(&tab)
            .map_or(&self.input, |e| &e.field)
    }
}
