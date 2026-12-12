## Aulora 1.9.1

### Switching conversations

- Desktop and web keep member names, presence and unread badges visible
  while the next channel loads.
- On desktop, web and mobile, switch back to the previous conversation
  within a minute to see its latest 100 messages without waiting for a
  reload. Opening a third conversation replaces the previous one in the
  cache. A first visit can still take a moment to load.
- Mobile releases idle message subscriptions while keeping foreground
  alerts working. Temporary connection errors no longer blank the timeline.

### Workspace improvements

- Desktop and web show a short preview under note titles. Use the Library
  menu to switch between Unfiled and All notes, and Library options to
  manage tags or find archived notes.
- Workspace navigation, dialogs, board filters and transcript rows have
  updated layouts. Compact mention markers are back in chat.

### Upgrade and availability

- No migration or client version change is required to keep using your
  server. Discovery API version 1, client version policies, feature flags
  and desktop rollout settings are unchanged. Older servers omit note
  previews.
- For Coolify, set the Branch field to `v1.9.1`. If you need to roll back
  this update, redeploy `v1.9.0` with the same configuration and data.
- Windows installers are unsigned and may show an unknown publisher warning.
  The iOS IPA is for App Store submission. Mobile store availability depends
  on approval.
