# Google and GitHub

There are two different things here. People can **sign in** with Google or GitHub, and they can **connect** an account to work with it: calendar, files, issues and pull requests. Each needs a setup of its own, and you can have one without the other.

In the addresses below, put the public address of your server in place of `https://team.example.com`. They have to be entered exactly like that.

## Sign in with them

Make an OAuth app at GitHub, or an OAuth client for a web application in the Google Cloud console. Enter this address for the way back:

| Service | Address |
| --- | --- |
| GitHub | `https://team.example.com/api/auth/callback/github` |
| Google | `https://team.example.com/api/auth/callback/google` |

An owner then enters the ID and the secret in the settings of the server, under **Sign-in**. The same can be set in `aulora/.env`, as `GITHUB_CLIENT_ID` and `GITHUB_CLIENT_SECRET`, or `GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET`.

## Connect GitHub

This takes two presses, one in Aulora and one at GitHub:

1. As an owner, open **Connected accounts** in a browser. Below **For owners: this server**, press **Register a GitHub App**. For an organization, enter its name first.
2. At GitHub, press **Create GitHub App**. If the name is taken, choose another one.
3. Install the app at GitHub for the repositories that your team works with.

You don't have to copy anything or start the server again. GitHub shows the app publicly, but whoever installs it elsewhere gets nothing from your server.

## Connect Google Calendar

1. In the Google Cloud console, switch on the Google Calendar API.
2. Make an OAuth client for a web application, with `https://team.example.com/oauth/google/calendar` as the way back.
3. Put the ID and the secret into `aulora/.env` as `GOOGLE_CALENDAR_CLIENT_ID` and `GOOGLE_CALENDAR_CLIENT_SECRET`, and run `auloractl install`.

If Google can't reach your server, for example inside a company network, set `GOOGLE_CALENDAR_PUSH=off` too. Aulora then asks every ten minutes for what is new.

## Connect Google Drive

1. Make a **project of its own** in the Google Cloud console, and don't use the one for signing in or for the calendar. If somebody disconnects Drive, Google takes back everything in that project at once.
2. Switch on the APIs for Google Drive, Docs, Sheets and Slides. The only permission that Aulora asks for is `drive.file`, which covers the files that somebody picks and no others.
3. Make an OAuth client for a web application, with `https://team.example.com/oauth/google/picker` as the way back.
4. Put the ID and the secret into `aulora/.env` as `GOOGLE_DRIVE_CLIENT_ID` and `GOOGLE_DRIVE_CLIENT_SECRET`, and run `auloractl install`.

## Switch it on for the workspace

GitHub, Google Calendar and Google Drive are off in a new workspace. An administrator switches on each one under **Features** in a browser, under **Parts of Aulora** in the desktop app. Then everybody connects their own account under **Connected accounts**, and sees there only what is theirs.

Switching a service off deletes nothing. It rests until you switch it on again.

## If it doesn't work

| What happens | What to do |
| --- | --- |
| Google or GitHub complains about the address for the way back | It has to be the same to the letter, with `https://` and without a `/` at the end |
| "This server isn't set up for GitHub, Google Calendar or Google Drive" | The ID or the secret is missing. **For owners: this server** says which |
| It is set up, and people still don't see it | Switch it on for the workspace |
| Google says that the app isn't verified | Google asks that of apps that people outside of your organization use. In a Google Workspace of your own, make the app internal |
| A repository is missing | Install the GitHub App for it, and look whether the person may see it at GitHub |
| An account has to be connected again | The person or the service has ended the connection. Connect again with the same account |
| GitHub's answer was lost while you registered the app | Delete the new app at GitHub, and start again |
