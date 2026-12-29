# Google Calendar in HexNotch

Open Calendar and select **Connect Google Calendar**. In a configured build, choose **Sign in with Google** and allow both permissions in the system browser. Start with your primary calendar, then click calendar names to show or hide others. Click **Change** in a new event to pick a visible calendar you can edit.

**New task** stays local. **New event** creates a Google event. Dates use YYYY-MM-DD and times use the PC's local 24-hour clock. For an all-day event, enter the last day you want included. Google stores the following day as the exclusive end. **Custom** accepts an RFC 5545 rule such as `FREQ=WEEKLY;BYDAY=MO,WE;COUNT=10`. Choose which meetings to change before saving or deleting a repeating event.

**Sync now** requests a refresh. While Calendar is visible, HexNotch refreshes the displayed range and the selected day about every 90 seconds. Cached dates remain available offline. Pending changes retry in the background while the app runs, including after a restart. When Google has a conflicting version, open **Review changes** to compare and choose. A series change can require several Google requests. Stopping a partial change leaves completed requests in effect.

## Configure a developer build

Only the app maintainer performs these steps. An unconfigured build shows an explanation instead of attempting a sign-in.

1. In [Google Cloud](https://console.cloud.google.com/), create or choose the HexNotch project and enable the Google Calendar API. Configure Google Auth Platform branding, audience and test users. Use a dedicated test account and disposable calendars.
2. Add the two [Calendar permissions](https://developers.google.com/workspace/calendar/api/auth) below. Create a [Desktop app OAuth client](https://developers.google.com/identity/protocols/oauth2/native-app) and download its JSON outside this repository. Never use a web server client or a service account key.
3. In PowerShell at the repository root, run the following with the actual path. The values are compiled into the binary. A desktop client cannot keep an embedded client secret confidential. PKCE and a per-attempt state value protect the authorization flow.

```powershell
$client = (Get-Content -Raw -LiteralPath 'C:\private\hexnotch-desktop.json' | ConvertFrom-Json).installed
if (-not $client.client_id) { throw 'Select the Desktop app client JSON.' }
$env:HEXNOTCH_GOOGLE_CLIENT_ID = $client.client_id
$env:HEXNOTCH_GOOGLE_CLIENT_SECRET = $client.client_secret
try {
    cargo build --locked
} finally {
    Remove-Item Env:HEXNOTCH_GOOGLE_CLIENT_ID, Env:HEXNOTCH_GOOGLE_CLIENT_SECRET -ErrorAction SilentlyContinue
    Remove-Variable client
}
```

4. Launch `target\debug\HexNotch.exe` with no other instance running. Complete sign-in within three minutes. Windows must allow an ephemeral callback on IPv4 loopback. No public callback server is involved.
5. For the Windows release workflow set the repository variable `HEXNOTCH_GOOGLE_CLIENT_ID` and Actions secret `HEXNOTCH_GOOGLE_CLIENT_SECRET` for the production Desktop app client. Both artifacts use the same executable. Keep the downloaded client JSON out of version control. Verify the client is present in the tagged build before distribution.

## Scope justifications

| Permission | Why HexNotch requests it |
| --- | --- |
| `https://www.googleapis.com/auth/calendar.calendarlist.readonly` | Identify the primary calendar, show subscribed calendars and their colors, and determine which calendars allow edits. |
| `https://www.googleapis.com/auth/calendar.events` | Read and change events in selected calendars, including shared writable calendars, series, and individual exceptions. Read-only access cannot save offline edits. |

## Calendar privacy disclosure for review

HexNotch connects directly to Google to list calendars and synchronize selected calendars. Google receives the authorization request, calendar queries and event changes. Google may notify meeting guests. When an event series changes, HexNotch may read exception information beyond the displayed dates to preserve moved and canceled meetings. Local HexNotch tasks stay on this device.

HexNotch stores calendar identifiers, calendar metadata, cached events including associated meeting data, and pending changes in `%LOCALAPPDATA%\wi-notch\google-calendar.sqlite`. The Windows user profile protects access to this file. Event data is stored in ordinary SQLite records. The refresh token is separately encrypted with Windows user-scoped DPAPI. Access tokens stay in memory. The Calendar integration does not send event contents or credentials to HexNotch diagnostics.

Cached records remain on this PC until replaced or disconnected. Hiding a calendar changes visibility. To remove local calendar data, resolve or discard pending edits, then select **Disconnect** and **Remove account**. This leaves Google events and HexNotch tasks intact. To revoke Google authorization as well, remove HexNotch from [Google account connections](https://myaccount.google.com/connections).

## Verification checklist

- Run `cargo test --locked`. Simulated Google responses cover interrupted writes, conflicts, pagination, recurrence and retries. Windows tests exercise token protection. No live Google account is required for these tests.
- With a configured test client, check cancellation, partial consent, successful consent, restart, revocation, reconnect and rejection of a different account. Test the portable executable and installed app independently.
- Verify visible calendars, a read-only subscription, week and month markers, all-day and overnight dates, daylight saving transitions, long event names and local tasks. Create, move, edit and delete from both apps. Compare the result after each sync.
- Move one weekly meeting and cancel a second. Exercise each scope. Interrupt a future edit during the split and restart. Verify both exceptions, the remaining count and absence of duplicates. Review any ambiguous recurrence change before applying it.
- Save offline, restart offline, then reconnect. Create a conflicting change from Google. Verify both conflict choices and unrelated pending edits. Disconnect and confirm that the local calendar tables are empty.
- Before public rollout, confirm the verified domain and support contact, publish a reviewed privacy policy linked from the homepage and consent screen, and prepare a video showing the requested permissions and actual features. Complete [Google's sensitive scope review](https://developers.google.com/identity/protocols/oauth2/production-readiness/sensitive-scope-verification). Test-user access does not establish public availability.

