# Sermocino

A Twitch bot for Windows that runs on your own PC. Open it when you go live, close it when you're done.

Sermocino is in early development. There is no download yet; an installer will come with the first release.

## What it does today

- **Tray app.** Lives in the system tray, and the tooltip shows how many viewers it knows. Closing the window keeps it running; **Quit** in the tray menu stops it.
- **One copy at a time.** Opening Sermocino again brings back the window that's already running.
- **Status window.** Shows your viewers, total points, timers and where your data is kept.
- **Twitch setup inside the app.** A short wizard walks you through it. You use your own Twitch developer app, a Twitch account for the bot, and your channel account. In the Twitch developer console, add this OAuth Redirect URL to your app: `http://localhost:17386/callback`. Then paste the app's client ID and secret into Sermocino and sign in with each account: Sermocino gives you a sign-in link to copy, so you can open it in whichever browser is signed in to that Twitch account. You can come back to any step later.
- **Secrets stay in Windows Credential Manager.** Your client secret and sign-ins are never written to a file or to the logs.
- **Start bot and Stop bot.** Press the button in the window or use the tray menu. The bot is connected to your chat only between Start and Stop. If your internet drops, it keeps trying to reconnect by itself.
- **`!ping`.** When you or a moderator types `!ping` in chat, the bot answers `Pong — Sermocino is connected.` Viewers get no answer.
- **Test and Real.** The switch at the top of the window picks a profile. Test has its own database and sign-ins, so you can try things out on a test channel without touching your real setup. Switching while the bot runs stops it first.
- **Fresh database.** If the database won't open, the window offers to move it aside and start with an empty one. Nothing is deleted.

## Requirements

- Windows 11

## Where your data lives

| What | Where |
| --- | --- |
| Database (Real profile) | `%APPDATA%\Sermocino\sermocino.db` |
| Database (Test profile) | `%APPDATA%\Sermocino\sermocino-test.db` |
| Databases moved aside by **Fresh database** | `%APPDATA%\Sermocino\backups\`, named after the database with the date and time added, for example `sermocino-set-aside-20261220-101500.db` |
| Logs (one file a day, 14 days kept) | `%LOCALAPPDATA%\Sermocino\logs\` |
| Twitch sign-ins | Windows Credential Manager, entries ending in `.Sermocino` |
