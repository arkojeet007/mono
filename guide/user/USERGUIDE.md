# User guide

Start with [profiles and workspaces](#profiles-and-workspaces),
[documents](#documents), [writing](#writing), or [tasks](#getting-things-done).
For installation and maintenance, see [installing Koru](#installing-koru),
[updates](#updates), and [where your work is kept](#where-your-work-is-kept).
The [user guide index](README.md) also links MCP client and social-account setup.

## Socials (experimental desktop MVP)

Choose the **Socials megaphone** in the left navigator, or press **Alt+8** (`⌃⌘8` on a Mac), in
a workspace. Typing *socials* on a new tab also opens it. The left pane has Scheduled,
Drafts, expandable Channels and Connect account. This prototype saves
authoring work, connects X, LinkedIn profiles and Pages, and Reddit, and publishes
scheduled text posts from an assigned device while Koru Agent is running.
X also supports threads.

1. Choose **Connect account**, select the provider and enter your app's public
   Client ID. For X, use a Native App with
   `http://localhost:48179/oauth/x/callback` registered; follow the
   [X configuration instructions](socials/X-OAUTH.md). LinkedIn requires an
   app with native PKCE enabled by LinkedIn and permission to publish. For a
   Page, also enter its numeric **Page ID**; your authenticated member account
   must be allowed to publish for that Page. The channel uses the Page ID as its
   label. See [LinkedIn setup](socials/LINKEDIN.md). Reddit requires an
   approved installed app with identity and submit access; see
   [Reddit setup](socials/REDDIT.md). Authorize in the
   browser, then return to Koru and wait for connection to finish. Tokens are
   obtained by the browser flow and saved in this device's credential vault;
   the form does not need a Client Secret or a pasted token. You can cancel
   while waiting. LinkedIn access must be renewed through the browser when it
   expires; X and Reddit use refresh grants. Connecting an account does not
   schedule existing drafts.
2. Choose **New post**, enter the original text and select destinations.
   **Customize for each network** opens previews. **Edit** makes a destination
   independent; **Use original** restores following of the post's original
   text. X previews split a long original into a thread. An edited X variant
   is a single post and must pass the local length check. Reddit needs a subreddit
   and title; flair is entered manually where required.
3. Choose **Save draft** to retain unfinished work without a schedule.
   Saving is explicit. Ctrl+S saves the open post and keeps its current
   scheduled/draft state. Wait for Saved. If saving fails, the composer keeps
   your changes so you can retry.
4. To save a schedule, select a future local date and time and choose
   **Schedule**. Dates follow the device's locale and time zone. The calendar
   lets you change week, return to Today, filter by account or drag an editable
   post to another time. Overlapping cards appear beside each other. Choose
   **List** to see scheduled posts across dates, and **Calendar** to return.
   You can also open a post and edit its date/time without dragging it.
   Unconnected destinations still need connection;
   a scheduled card is not confirmation of publication.

The first save assigns a new post to this device for publishing. Keep that
device awake, online and running Koru Agent when the post is due. The main
window can be closed while the Agent continues. A copy synced to another
device keeps its original publishing owner; there is no automatic takeover or
cloud publisher. Older posts labeled **Saved only — no publishing device**
must use **Create a copy** before they can be scheduled. The copy starts as a
draft with a new identity and no delivery history.

When delivery starts, its text and destination details are frozen, including
Reddit's subreddit, title and flair. Each confirmed X thread part is
saved before the next part is sent. **Open published post** opens a confirmed
post on its provider. A temporary safe-to-retry failure may show **Waiting to retry**.
For **Failed** or **Needs connection**, fix the cause and use **Retry failed
delivery**; this asks the original device to continue without resending its
confirmed parts. Reconnection must be to the same provider account. A frozen old
destination with no account identity requires a new copy with a connected
account selected.

**Check publication** means the provider may have received a post even though Koru did
not obtain a confirmed result. Koru does not retry that part automatically,
and the Retry action does not override uncertainty. Check the provider account
before creating another post. **Cancel remaining posts** saves a request for
the publishing device; wait for its cancellation result. Published parts
stay on the provider, and cancellation cannot retract a request already sent. If the
publishing device is offline, the request remains pending until it returns.

Expand a channel to see **Queue** and **Posts**. Queue shows its saved upcoming
posts, soonest first. Posts shows locally confirmed publications; it does not
download an account's remote history. **Feed** and **Inbox** are disabled and
will come later. **New post** on a channel selects that account, and **Open in
schedule** opens the calendar for it. Counts describe the local saved records.
An account synced from another device needs its own connection here. Connected
on this device means a local credential is present; the remote grant can still
expire or be revoked.

The original and network forms have separate scrollbars when their controls
do not fit; long text and thread previews scroll inside their text areas.
Tab/Shift+Tab moves among currently visible controls, and Enter or Space
activates a focused action. Scroll to bring additional controls into view.

To start from an existing text document, right-click its Explore row or its
document tab and choose **New post**. Socials copies the saved text and keeps
the source's identity. Formatting, media and embedded references are excluded.
Later edits to the source do not update this copy.

Closing the tab/window or switching workspace/profile asks you to resolve
unsaved composer work first. A blocked New post or close request brings that
composer back into view with **Unsaved changes**. Save it, or use **Close inside the composer** to
discard the current unsaved changes. **Delete** asks for confirmation and
removes the post from ordinary lists. Saved content remains available after
restart, but reopen Socials through its navigator icon, Alt+8 or a new tab;
its content tab does not yet restore.

These instructions describe the experimental implementation. X single posts,
threads, cancellation and calendar layout were confirmed by the user on
September 26, 2026. Native restart/offline recovery and token rotation still
need acceptance. LinkedIn and Reddit approval, live connection and publication
checks remain pending.
The Socials surface and navigator
rows do not yet expose screen-reader semantics
or mirror its layout for RTL languages.

## Koru Cloud

Settings uses searchable Appearance, Editor, Reminders, Terminal and System
pages; `Ctrl+,` opens it with the keyboard already in the search box. Page
names, new labels/hints and search terms follow the app language.
Search also accepts the existing English technical terms. On Windows, the
play button beside the reminder tone previews it without saving a preference.
Terminal theme, font and zoom apply to terminal output independently of the
app's appearance settings. Missing spelling dictionaries can be downloaded
from the Editor page; a failed download can be retried without replacing a
working dictionary with a partial one.

On **Manage › Koru Cloud**, each Cloud Workspace shows a growing document count while
syncing and **Synced** once its document pass completes. The summary counts
completed Workspaces. An edit makes that completion pending until a later pass
confirms it. Files stay on demand and do not hold document status open; expand
a row to inspect any separate file holds. Profiles sync independently within
the device's bounded session capacity.

An enabled Workspace keeps its Cloud status between connection checks; a
temporary gap between sync sessions does not mean you turned Cloud off. A
completed document pass remains Synced until invalidated or checked again.
If the app cannot read the Workspace's sync setting, it reports unavailable.

Profiles with **Cloud sync** turned on connect through Koru Cloud automatically.
You can open locally available workspaces while Cloud connects or retries; you
do not need another device online. Manage's **Koru Cloud** page shows Cloud
connection progress for these Profiles. “Syncing via Koru Cloud” describes the connection
path, not confirmation that every document is up to date. Turning Cloud sync off
returns the Profile to its existing device-to-device connection behavior.

**The Koru Cloud page.** Click the cloud status at the bottom of the Profile
popover to open **Manage › Koru Cloud** directly, including when Cloud is not
set up yet. In the **Manage** tab, **Koru Cloud** under *This
computer* in the nav (its *On* / *Off* says whether you have Cloud access) shows
access for your signed-in Koru account, whether you signed in with email,
Google, or Apple.

- **When you're signed out**, choose **Sign in with Google**, **Sign in with
  Apple**, or **sign in with email** at the top of the page. Finish in your
  browser. To choose another method while Koru waits, select **Cancel**.
- **When Koru can't connect**, a card at the top says so, with **Try again**
  and **Continue offline**; your local Profiles stay available. A Profile's own
  page points here with *Can't reach Koru — see Koru Cloud*.
- **Account** names the account this computer is signed in to and, after
  *Signed in on this computer*, when Koru Cloud last **checked** that sign-in.
  Koru renews it every time it starts and again as it runs, so the time is
  normally recent; an old one means Koru has not reached Koru Cloud since.
  Beside it is
  **Accounts…** — the account chooser, which also opens from *{n} Profiles
  hidden* under the nav's Profiles. Up and Down move in it, Enter chooses,
  Escape closes it, and the wheel scrolls a long list. **Add Account** starts
  sign-in.
- **When this computer's Profiles belong to another account** than the one
  you signed in with, a card under Account says *This device has Profiles from
  another account*, with **Create a new Profile with** your email, **Sign in
  with another Google Account**, and **Continue offline**.
- **No Cloud access or current subscription:** *One subscription covers every profile on this computer.
  Each signed-in profile chooses whether it syncs.*, the list of what Koru Cloud
  includes, **Subscribe to Koru Cloud** (the website's pricing page) and
  **Learn more**.
- **Subscribed:** a dot before the title, *Subscribed · syncing 1 of 2
  profiles*, and **Manage subscription**, which opens the website's dashboard,
  where you can sign in and manage the plan. A scheduled cancellation remains
  manageable until it ends.
- **Complimentary access:** *Subscribed · syncing 1 of 2 profiles*, just like a paid
  account. An active grant enables desktop sync without a paid subscription. There is no
  **Manage subscription** button unless you also have a subscription to manage.
  An unpaid current subscription remains manageable but says *Cloud access is
  inactive* when neither paid access nor a complimentary grant applies.
- While the subscription is being checked, could not be checked (**Try
  again**), or you are signed out (**Sign in with Google**), the page says so in
  one line.
- **A build with no Koru Cloud** — one made from source without a Cloud
  configured — says *This build of Koru has no Koru Cloud server, so sign-in
  and Cloud sync are off.* instead. The account row reads *Not set up in this
  build*, each Profile's row *Koru Cloud isn't set up in this build*, the nav
  says *Off*, and there is no **Try again**, no **Accounts…** and no sign-in:
  this is not an outage, and nothing is retried. First run opens the local
  setup modal directly, and a Profile's *Sign-in and sync*
  says the same. [CONTRIBUTING.md](../../CONTRIBUTING.md) explains how to give a
  build a Koru Cloud.

Cloud access is checked again each time the page comes to the front, so
return to Koru after changing the plan or grant. This page reports access, not
whether documents have finished syncing through Cloud.

**Turning Cloud sync on.** Under **Which profiles sync** on the Koru Cloud
page, each Profile on this computer has a row: its tile and name, then who it is
signed in as and whether it syncs. A signed-in Profile carries a **Cloud sync**
switch; switch it on and that Profile's workspaces sync through Koru Cloud:
another device of yours receives them even when this one is closed. The row
says what is happening underneath — turning on, connecting, or syncing via Koru
Cloud. The Profile's own *Sign-in and sync* section offers **Sync off | P2P |
Cloud** for the Profile and each Workspace. Cloud is only live for a Profile of
the account you are signed in to and only while that account has Cloud access;
otherwise it
is shown dimmed with the reason. A Profile that belongs to your account but
is not linked to the Google Account you are signed in with reads *Not linked
to this sign-in*: after you unlink a Google Account from a Profile, that is
how the Profile looks on a computer signed in with it. The Profile and its
workspaces stay on this computer and do not sync from it. **Connect…** on
its row opens the Profile's page, where **Connect to your account** links it
to the Google Account you are signed in with again; Koru may ask you to sign
in with Google once more first. A Profile that
is not signed in says *Not
signed in* and offers **Sign in…**, which opens that Profile's page at its
*Sign-in and sync*.

**Linked devices default to P2P; connected Profiles default to Cloud.**
Linking your devices enables P2P for existing content still using the default
setting as well as new content. A Profile or Workspace you explicitly set to
Sync off remains off. Cloud mode also allows P2P transfers with linked devices,
including files. These choices apply to this device; no files are removed.

**A Profile connected to your Cloud account starts with Cloud sync on.**
Sign in on a new computer and create your first Profile, choose one your
account already has, or create another Profile for the account you are signed
in to, and it syncs through Koru Cloud without the switch being touched and
without the question below. A Workspace you had switched off on another
device stays off. It starts once the
account's subscription is current; if you subscribe afterwards, it starts the
next time the Koru Cloud page checks the subscription. Switch it off and it
stays off. Existing connected Profiles also default to Cloud unless you have
explicitly selected Sync off or P2P. This is on the desktop; a Profile created on a
phone still waits for its switch.

**The switch is all there is to it.** Switching Cloud sync on for a Profile
syncs the Profile and every Workspace under it, and Workspaces you make
afterwards follow. Nothing is asked. (Koru used to ask whether the Profile's
Workspaces should move as well, and a switch left on with that question
unanswered synced nothing.) A Workspace you have switched off yourself on
another device stays off until you switch it on. This switch is on the
**desktop**; each device decides for itself, so switching this laptop on
changes nothing on your phone.

**Sync off** stops both peer and Cloud transfers on this device. **P2P** allows
linked-device transfers without Cloud. Turning off the Koru Cloud page's switch
selects P2P. A Workspace cannot select a mode above its Profile: choose Cloud
for the Profile first to allow a Workspace to use it. Workspaces following the
Profile keep following when its mode changes; direct Workspace choices remain
exceptions unless the Profile is lowered below them. Nothing already on this
device is removed, and your other devices keep their own setting.

**How far a Profile has got.** A Profile whose Cloud sync is on has **Show
sync progress** under its row on the Koru Cloud page. Open it and the row shows
one summary line — *18 of 18 workspaces on Koru Cloud · 412 of 1,208 files · 3
held* — and one row per Workspace with its documents, its files and what it is
doing now: *27 of 27 documents · 169 of 270 files · sending · via Koru Cloud*.
A held Workspace gives its reason in the same words as that Workspace's Cloud
sync tab. *Documents* counts the documents Koru Cloud holds as they are on this
device, so it appears once Koru has checked; until then the row shows files
only. One Profile's progress is open at a time — opening another closes the
first — and **Hide sync progress** closes it. It refreshes every second while
the Koru Cloud page is the tab in front, and not at all otherwise. Every
Workspace is listed; the page scrolls. A local-only Profile shows none of
this.

**Which documents a held Workspace is waiting on.** A held Workspace's row has
a small triangle beside it: click it, or Tab to it and press Enter or Space,
and the row opens onto one line per document that uses a file Koru Cloud does
not have yet — *Trip notes · 6 files · waiting for Pixel 8*. The device named
is the one that first stored those files; when Koru knows of no such device
among yours, the line says *no device online has it* rather than guessing.
A document with six missing pictures is one line, not six, and a long list
stops after twenty lines with *and N more*. Opening a row changes nothing: it
does not retry anything or ask Koru Cloud again sooner. Click the row again to
close it. A Workspace held for another reason — a metered connection, your own
pause — opens onto *No document is waiting for another device.*

**The same, on an Android phone.** Tap the workspace name at the top, open
**Sync & devices** under the profiles and tap a Profile; or long-press a
Profile in that sheet and choose **Sync status**. The screen shows the same summary line, the same
row per Workspace and the same counts as the desktop pane, in the same words; a
held reason reads as it does on that Workspace's *Files and pictures* card. Tap
a held row — or one with files parked — to open it onto the documents it is
waiting on, twenty lines at most, and tap it again to close it. Every
Workspace is listed, since the screen scrolls. It refreshes every five seconds
while it is on screen and stops as soon as you leave it or switch apps. For a
Profile without Cloud sync on this phone, the screen says *Off, or not signed in
on this device* (or, on a build with no Koru Cloud, *Not available in this
build*).

**Files.** A file — a picture, a PDF, an archive — travels the same way a
document does, and it prefers the short route: if another of your devices is
reachable on the same network it comes from there, and Koru asks Cloud only
when it cannot. A device that goes offline part way through costs nothing but
the rest of the download — what already arrived is kept. Between two desktops
a file is never sent through a relay server, so on a network where they cannot
reach each other directly it goes through Cloud instead.

The Cloud sync tab counts the document in front of you: *Images — 7 of 7
synced* for its pictures and *Files — 1 of 1 synced* for everything else it
holds. How a whole Workspace is doing is on Manage's Koru Cloud page, which counts
**all** of its files under one heading and **never says everything is up to
date while anything is still moving.**

**Click a file and the panel explains that file.** Select one in the Files
list and the Cloud sync tab shows its name, its type and size, and where its
bytes actually are — on this device, on Koru Cloud, on both, or on neither —
with the reason underneath when something is holding it. Clear the selection
and the panel goes back to explaining the document you have open.

**A picture that has not arrived** shows a placeholder saying why, not a
guess. If another of your devices has it and is offline, the placeholder names
that device. If this device is simply not using Koru Cloud for that Workspace,
it says so and tells you to turn Cloud sync on — you do not need to go and
wake another machine.

**What "Cloud sync off" means for files.** Files follow the same setting as
everything else, per Profile and per Workspace, and per device: a Workspace
this device is not syncing sends no file to anybody and asks nobody for one,
while everything local keeps working — you can still open, edit and export
your own content. That setting is the question above: until you have answered
it for a Profile, its Workspaces move no files, and the Koru Cloud page says so
rather than leaving you to guess.
For developers reviewing the Windows UI, **F12** opens a read-only floating
inspector in its own resizable window. Its pushpin toggles **Always on top**;
the window remembers its position, size and pin setting. Point and click in the
app to inspect without activating the target; pause picking to navigate normally.
F12 resumes paused picking, or closes the inspector when picking is active.
The inspector's X always closes it and leaves the app open. The inspector
has a header ruler toggle (F11) for spacing rays. Hierarchy is the left tab;
double-click a node to open its Details on the right and bring the inspected
app window forward if it is in the background. The mouse's Back and Forward
buttons, or Alt+Left and Alt+Right, step between the two tabs as in a browser.
The first version
covers shared buttons, icon buttons and selected drawing/layout seams, with
incomplete coverage clearly reported.

On Android, **Sync & devices → Link a device** opens on **Scan QR code**: tap
the dark frame and Koru prepares Google's QR
scanner before opening its camera. The first use may need an internet connection
to download the scanner component. **Cancel** stops preparation; leaving the page
or backgrounding Koru also prevents a delayed scanner from opening. If it cannot
start, retry after checking Google Play services or paste the link code instead.
Koru itself does not request camera access for this Google-hosted scanner.

On Android phones and tablets, documents open in read mode. Tap the pencil in
the top bar, then tap a text block to type. Changes save locally after a
1.5-second pause in typing and sync with connected devices. **Done** flushes
pending text immediately, dismisses the keyboard and returns to
reading once pending saves finish. **Enter** starts a new paragraph at the cursor
and moves typing there immediately; text after the cursor moves with it.
**Add paragraph** adds a blank input at the end. Code keeps Enter within its
block. Paragraph spacing and typography stay the same in read and edit modes. Existing formatting
and references are retained, but formatting controls and table editing are not
available yet. If saving fails, the draft stays on screen: retry or copy the text
before choosing **Use saved text**, which asks before discarding the draft.

Android's Developer screen includes an account worker row with its current
stage, enrollment target, stable failure code and retry time. During the mobile
account rollout, `account_trust_not_ready` means the account service has not
been activated; local content and existing linked devices remain usable.

How to drive Koru. The full key list is [at the end](#every-key); the rest
explains the handful of behaviours that are not what you would guess.

## Global Koru Voice on Windows

Koru can type what you say into another app. It is switched on in Koru, in
**Settings > Voice**, under **Other apps**. The card is there on Windows while
the Koru Agent is running.

**Dictate into other apps** is the switch. Koru types into the app you were
using, and refuses password and protected fields. The first time you switch it
on, Koru also starts silently when you sign in to Windows, so the shortcut
still answers after a restart; the line under the switch says so beforehand.
That is the same setting as **Start Koru when you log in** in **Settings >
System**, and you can switch it off there. It never opens a Koru window at
sign-in.

**Shortcut** is the chord that works in every app. Choose one from the list:
`Ctrl+Shift+D`, `Ctrl+Alt+D`, `Ctrl+Shift+M`, `Ctrl+Alt+M`, `Ctrl+Win+D`,
`Shift+Win+D`, `Ctrl+Alt+Space` or `Ctrl+Shift+Space`. Koru uses the physical
key, so `Ctrl+Alt` works even when the keyboard layout treats that pair as
AltGr. If another app already uses the chord you chose, the line under
**Shortcut** says so and names the chord Koru is still using.

Notification area > Voice > **Start dictation** starts one into the app you
were using. While dictation into other apps is switched off, it opens
**Settings > Voice** instead, where the switch is. While a dictation is under
way it does nothing: the pill is already showing it.

While Koru is listening, a small status pill appears above the bottom center of
the monitor containing the selected field. It says Listening and shows a coarse
meter; Finishing replaces it after capture stops. The pill never takes focus,
even when it appears, updates, or disappears. Click its square stop control to
finish and keep the words. A refusal or a failure appears in the pill briefly:
a password or protected field, a target that changed or went away, the
microphone or the speech model not being available. When no status is shown it
performs no background animation or rendering.

There is one view: the **document editor**. A document holds prose, and it holds
**task lists** — `/List - Tasks` makes one, and inside it every line is a task
that nests, reorders and ticks. A large part of this guide is written about that
list, because it is where structure lives; the rest of a document is prose and is
covered under [Documents](#documents). Calendar and kanban are not available yet.

**The outline used to be a view of its own**, and it is gone — a task list inside
a document is what replaced it, with the same keys. Where this guide says "the
outline", read "a task list".

## Mobile foundation

**The first time Android opens, it asks one thing: how you want to start.**
**Sign in with Koru Cloud** signs you in with Google, Apple or email — Apple
and email finish in your browser and bring you back to Koru — and then lists
the Profiles in your account; **Sync all profiles** brings every one of them
to the phone, and **Choose Profiles** opens the Account page if you want only
some. **Use offline** needs no account: scan the code your computer shows, type
it, or show this phone's own code to the other device. **Not now** opens Koru
with nothing linked, and both ways stay available afterwards under **Sync &
devices**. A phone that already holds your work, an account or a linked device
is never asked.

**After that Android shows one workspace at a time, behind four tabs.**
**Today** lists what is due today, overdue work included, and then the pages
you changed most recently. **Docs** holds the workspace's **Pages** and
**Files**, with a search field that narrows the list to the titles matching
what you type. **Tasks** shows the same five queues as the computer (Today,
Next, Upcoming, Later and Completed) and the workspace's lists, each with how
many open tasks it holds; tap one to see its tasks. Tap the circle beside a
task to tick it off, and tap it again to undo that; ticking a task also ticks
everything inside it, as on the computer. Tap the task itself to open the page
it is written in. A task you added straight to a list is not written in a page,
so tapping it does nothing. The **…** beside a queue's or a list's name opens
the same two choices as the computer's: **Show recently completed**, which
keeps what you ticked since yesterday on the page, struck through, and the
order, by **Due date**, **Priority**, **Modified** or **Manual**. The phone
keeps that choice until the app is closed. You cannot add a task from these
lists yet: do that inside a page, or on your computer. A checkbox in a page that
was never made a task is not counted, on the phone or the computer. **Chat**
is in the bar and says that it is not on the phone yet: Koru's AI chat stays
on your computer for now.

**Tap the workspace's name at the top to switch.** The sheet shows every
Profile on the phone across the top and the current Profile's workspaces
beneath; tap one to go there. Koru reopens on the workspace you left, and each
Profile remembers its own. Long-press a Profile to rename it, turn its Cloud
sync on or off, or open its **Sync status**; long-press a workspace to rename,
archive, delete or restore it. The **⋯** beside *Workspaces* shows archived
and deleted workspaces and changes the order.

If no workspaces have arrived on Android, the tabs explain that
workspaces from your other devices will appear as they sync. Keep a device with
that Profile online; you can switch Profile or use content already on this
device. The message clears when workspaces arrive. Workspace creation on mobile
is not available yet.

On Android, tap the workspace name at the top to reach **Sync & devices** and **Settings**; open **Account** from either to sign in with Google
or **Sign in with Apple** and choose authorized Profiles to sync. Apple opens
in your browser; after you approve, Koru comes back by itself. If the browser
instead shows *Finish signing in to Koru*, press **Open Koru** there. The account name is separate from
the Profile name. Each Profile shows whether it is stored on this device and
whether another source device is registered; a registered source may be offline.
If there are no authorized Profiles, create one on desktop and refresh the list.
Android does not create Profiles in this flow.

Returning to Android refreshes the authorized Profile list with the saved Koru
account session. A Profile created while the app was in the background should
appear without signing in to Google again. Google sign-in is needed only when
the saved account credential can no longer be restored or refreshed.

Choose **One Profile**, **Several Profiles**, or **All current Profiles**, then
press **Apply selection**. All current Profiles captures the authorized rows
when you choose that mode. Later grants do not expand its checks or an already
submitted request; choose All again to include them. Several Profiles lets you
change individual checks, and an empty selection clears unfinished connections
without removing completed trust or local content.

When a source is unavailable, open Koru on a desktop with that Profile and check
its connection, then use **Retry Profile connection**. You can cancel enrollment
without deleting local content. Access being ready does not mean every document
has arrived: **Open local Profile** appears when the local Profile is observed.
**Continue with local content** remains available during sign-in or an outage.
Signing out keeps local content and existing QR links. If the app was stopped
before a new session was saved securely, sign in again; a saved session restores
normally. After an app update, that saved session also refreshes the device's
registered app and sync protocol versions automatically, so relinking does not
require another Google sign-in. These account screens are translated into the
eight supported Android languages; live provider and two-device acceptance
remain unverified.

Android reads its Profiles, workspaces and pages from its embedded,
replicated Koru Store. Tap a page in **Today** or **Docs** to read it complete;
tap a file to see what it is and open or share it.
An outlined cloud beside the pencil means this document's Cloud transport is
currently active. If Koru cannot positively establish that state, the icon is
hidden; it does not use peer activity or account sign-in as a substitute.
The reader shows headings and formatted prose, quotes, tasks, nested bulleted,
numbered, lettered, Roman and checkbox lists, code, tables, dividers, images,
canvases, contacts and embedded references. Tapping a document link opens that
document; an in-page block link scrolls to the block, and a web link opens in
the system browser. Documents are deliberately read-only on Android in this
slice. Synchronized images are loaded through the Store and visibly fall back
when their bytes are unavailable.

### Files and pictures on a phone

A picture pasted on a desktop arrives on the phone on its own, with the desktop
switched off: the phone fetches it from Koru Cloud on the same pass that brings
the documents. While it is on the way the document shows a placeholder, and
when it lands the picture appears where the placeholder was — you do not have
to leave the document and come back. **A file shared into Koru travels exactly
the same way**, whatever it is: a PDF, a video, an archive. Everything below
says *file* because none of it has ever been about pictures only.

**Open a workspace and it says what its files are doing.** Above the Documents
and Files tabs is a card with one sentence and four numbers: how many files
this workspace refers to, how many are on this phone, how many Koru Cloud has
confirmed it holds, and how many are moving right now. While something is
moving it shows a progress bar and the size that has gone. It never says
everything is on Koru Cloud while anything is still in flight, and it is not
shown at all for a workspace with no files.

The sentence says which of these is happening, because they are different
things and only some of them are yours to fix:

| What it says | What it means |
| --- | --- |
| Moving files | Bytes are going in one direction or the other, right now |
| Every file is on Koru Cloud | Nothing outstanding, nothing moving, and Cloud has confirmed it holds this workspace |
| Waiting for an unmetered connection | A paid connection. It clears on Wi-Fi, or you can allow it here |
| Data saver is on | Android's own setting. The same allowance answers it |
| Waiting for a connection | No network. Nothing to do but wait |
| Paused | Transfers for this workspace were paused. It does not clear on its own |
| This workspace does not transfer file bytes | Its transport mode moves none. Not a pause, and asking for one file does not go through it |
| Not connected to Koru Cloud | No account has connected this workspace. Files stay here and on your linked devices |

When a count cannot be known — the pass stopped at one of those holds before it
looked — the number is shown as **—** rather than as zero. Zero would say your
pictures are not on this phone when they are sitting right there.

**On a paid connection, files wait and documents do not.** Text keeps syncing
on cellular; files and pictures are held until you are on a connection that
does not cost you, and both the card and the placeholder say so rather than
looking broken. Two ways past it: **Allow on cellular** on that card, or
**Settings → Files and pictures → Transfer on cellular**, which is the same
switch and is off until you turn it on; or **Download now** on a picture
itself, which fetches that one and leaves the rest waiting. Android's own data
saver holds files the same way and says that instead.

If the phone has no room for a file, it says so and stops — the file is not
half-written and nothing else on the phone is at risk. Free some space and it
will be fetched on the next pass. A transfer interrupted by Android closing the
app resumes from where it stopped rather than starting again, including after
the phone restarts.

Profiles, workspaces and documents are local durable copies and continue to be
available when the linked desktop is offline. iOS runs the same embedded store
and falls back to the mock services only when the native library is
unreachable, naming that reason in its diagnostics rather than impersonating a
healthy app. The Developer screen shows the platform/build, contract
version, active IDs, locale and active service implementation. Light and dark
appearance follow the device; see [the mobile guide](../../apps/android/README.md).

**Both phones name their build where you choose a Profile** — `v0.1.0 #7 - branch`,
small and grey: on Android at the foot of the switcher sheet and of **Sync &
devices**, on iOS in the bottom corner of the profiles screen — so answering "which build is this?" for a
bug report never means opening the Developer screen. The branch is there only
when the build was made from a git checkout.

Profile emoji and colour are shared appearance: changing either on desktop
updates the profile tile on linked Android and iOS devices after sync.

**Linking a device, and the devices you have linked.** On the desktop,
**Link a device…** (in the profile switcher, on the Welcome page, or at the
top of **Manage › Linked devices**) opens **Link another device** with two
tabs: **New device** shows a QR code and **Copy link code** for the other
device to use, and **Enter link code** takes the code the other device shows.
When the link succeeds the dialog says **Device linked**; **Done** (or Enter)
opens **Manage › Linked devices**, where the new device is listed. Escape
just closes it.

**Manage › Linked devices** is the one list of your devices. *This computer*
comes first: double-click its name to rename it in place — Enter saves,
Escape cancels, and clicking anywhere else saves too. Beside it is the **Use
relay** switch (below). Then every device linked to this one, each with a
small badge for its platform (WIN, MAC, AND, IOS) and a status line. **Unlink…**
asks before it removes a device; a device shown **via** another has no Unlink
here, and this computer can never be unlinked from its own list. Click a
device to see its history — what it last sent and when — on the same page;
**‹ its name** at the top (or Escape) goes back, **Load older** fetches
earlier changes, and clicking a document's update opens that document. The
list re-checks who is online every second, but only while the page is in
front. The nav's **Linked devices** row shows how many devices are linked.

**Every linked device says what it runs.** The linked-devices list — **Manage
› Linked devices** on the desktop, **Sync & devices** on Android — shows
under each name the version, channel, branch (development builds only) and
operating system that device last reported, and whether it is reached
*directly* or *through a relay* while online. The tone says how far apart two
devices are: a patch version apart is nothing, a minor version apart is drawn
in amber, a major version apart in red — the first thing to check when
something works on one device and not another. A row that leads with **Not
syncing · update …** names a device whose build no longer speaks the same
sync protocol as yours: it stays linked and listed, and nothing is lost, but
no content moves between the two until the named side updates. A device from
before this feature simply shows no build until it is updated.

**Linked devices converge on their own.** Once two of your devices are
linked and a Profile's sync is turned on on both, how you organize it — which
Profile a workspace sits under, what is in the Trash, what came back from it
— arrives on the other device and applies there. Nothing asks you to confirm
a move that came from another device, and nothing merges: two Profiles (or
two workspaces) that happen to share a name are two, on every device, and
stay two. A workspace that arrives under a Profile this device does not have
yet waits in the **Unassigned (from deleted Profile)** group at the top of
the Workspace menu, marked *Its Profile has not arrived yet*, and moves into
place when the Profile does. A Profile you keep **Local only** on a device never leaves it — not
its name, not its workspaces, not where they sit — whatever the same Profile
does on your other devices.

**What the sync icon says about your organization.** The switcher's sync
icon and each workspace row say how the organization stands with your linked
devices: **Up to date** when everything they offered has arrived; **Pending**
while something is still on its way — a workspace's place, a Profile, or a
change this device made while it could not yet send it; **Paused by your
settings** when this device keeps the Profile or workspace Local only, so
nothing moves until you change its sync under **Manage › Koru Cloud** (the
other device may have it on — that alone does nothing here); **Blocked by a
sync mismatch** when a workspace's own sync choice is above its Profile's,
which the same page corrects; and **Held for privacy** when another device is
keeping part of it to itself. *Up to date* is never claimed while something
is still owed, however many documents have already arrived.

### Sign in on another device

After Google sign-in, choose the exact existing Profile you want on this device.
Koru looks for a compatible online device that already has that Profile and
connects automatically. The waiting screen lets you continue offline or cancel;
your local Profiles remain visible either way. **Try again** on an enrollment
verification or save failure retries that connection directly rather than
starting Google sign-in again.

Each unfinished Profile connection keeps its own progress and retry time. If
several connections are pending, a slow source for one does not stop another
available Profile from connecting. Retry on a Profile row retries that Profile;
cancelling unfinished connections clears the selected account's remaining work.
Profiles already connected and local content remain available.

If connection requests are temporarily limited, Koru explains that it will retry
automatically. Your selected Profiles stay queued, and local content remains
available. Retry cannot shorten that server wait; there is no need to sign out
or restart. Android shows the same explanation in place of that Profile's
workspaces while it is waiting for the limit to clear.

On desktop, the existing-Profile chooser in **Manage
Profiles → Create Profile** offers **One**, **Selected**, and **All current**.
Choose One and a row for a single Profile, or Selected and check the rows you
want. Choosing All current captures the Profiles currently authorized for this
Google identity; **Connect selected** submits those checked rows. If new grants
arrive before submission, the mode becomes Selected and keeps the original
checks. Choose All current again to include the new rows. Profiles granted later
are never added to a submitted request. Changing mode does not reconnect a
Profile already completed.
Only authorized hosted Profiles appear in this chooser. Local-only navigation
continues to follow the separate account visibility rules.

Each row distinguishes local content, a registered source that may be offline,
and no registered source yet. You can select a Profile without a source and
wait for another device. **Refresh availability** reloads those observations;
it does not connect anything. Each unfinished row shows its own progress,
failure and retry time. **Retry Profile connection** retries only that row.
**Open local content** opens an observed local copy independently of enrollment;
connected trust alone does not mean all content has arrived.

The checked draft stays with its account when you switch. Refreshing its grants
removes revoked choices, including from a parked draft. A pending submission
keeps its exact original set. If command delivery is uncertain, Koru keeps the
choice visible and offers **Cancel unfinished connections** before you choose
again; it does not guess that the old request failed. Cancellation preserves
completed trust and local content. **Create a new Profile** and **Continue
offline** remain separate actions. From the local creation form, **Return to
account choice** reopens the retained chooser. Tab moves between modes, rows and
actions; Space or Enter activates the focused choice. Escape requests unfinished
cancellation when available, or returns to the local form.

In the desktop **Manage** tab, the **Koru Cloud** page lists your account's
Profiles that are not on this computer under **Which profiles sync**, after the
ones that are, each marked *Not on this computer* with a switch. Switching one
on adds the Profile while keeping the tab open, and it syncs through Koru Cloud
from then on. Its row shows the current connection status, and after a failed
attempt the same switch tries again. Choose the Profile from the Profile switcher when you want to work in
it; its first active workspace opens. If the workspace is still arriving,
Koru opens the Profile immediately with no workspaces and explains that they
will appear when a device holding them comes online. It selects the first one
when it becomes available. Existing workspace selections are preserved as more
content arrives.

**Waiting for another Koru device** means no eligible peer answered: open Koru
on the other device. **Update Koru on your other device** means an online peer
is too old for this enrollment protocol. **Koru can't connect right now** means
the account discovery service is unavailable, not that another device is
offline; Koru retries with a bounded delay.

Koru never joins Profiles because emails match. It connects only the Profile
you selected, and the new device is shown as connected only after both devices
have safely saved Profile-only trust. Cancelling or signing out clears unfinished
connection intent and disables new approvals on that signed-out device, but does
not remove an established device relationship. Use **Unlink…** in **Manage ›
Linked devices** when you intend to revoke trust.

**Unlink removes a direct trust relationship.** It does not remove that device
from every other device's network. If the device you unlink introduced yours
and is your only trusted path to the others, those transitive devices disappear
from your list too. Other devices may keep their earlier view until they receive
the revocation through an available trusted path. Unlink does not erase content
already stored on either device.

On Android, a signed-in account can reconnect without a QR code. Open
**Sync & devices** and choose **Relink** in the **Relink devices**
row. Koru submits all Profiles currently authorized for that account through
the normal Profile connection ceremony. The row immediately says **Waiting to
relink** and disables repeat taps. If no authorized device is online, it keeps
waiting beyond ten minutes and continues automatically when one returns.
Reopening the screen or restarting the app keeps pending enrollment waiting.
Bringing a peer online before choosing Relink does nothing: Unlink
remains a revocation. Relink creates fresh trust for a revoked relationship and
never restores its old trust record. It uses the saved Koru session and does not
open the QR scanner or Google sign-in. The row remains available when another
device is already linked so that one missing device can be recovered from a
larger set. Enrollment or scheduled retries already pending for that account
also keep Relink waiting. A terminal failure remains visible in the account
diagnostics. While the account and authorized Profiles load, the row stays
visible with loading text and a disabled action; signed-out users do not see it.

Clearing Android app storage creates a new device identity. If an already-linked
desktop later gossips the old identity back, the list shows the current phone as
**This device** and labels the same-named old row **Another installation**. That
row is historical peer identity, not this installation relinking to itself.
When it is shown **via** another device, unlink it on the named introducing
device; Android does not offer a local Unlink button for a transitive
relationship.

**Relay use is per device, and you can turn it off.** When two of your linked
devices cannot reach each other directly, they meet through Koru's own relay
server — run by Koru, not a third party. Every device has a **Use relay**
switch, on by default: on the desktop it is both in the menu of the Koru icon
in the notification area and in **Manage › Linked devices**; on a
phone it is the switch on the Devices screen (on Android, **Sync &
devices**). Beneath each desktop switch Koru names the relay this device uses and
whether it is currently *connecting*, *connected* or *disconnected*. Turning it off stops relayed
connections for **that device only**, and immediately — no restart. Devices
on the same network, or with a working direct connection, keep syncing, and
everything on the device itself keeps working; only sync that would have to
cross the relay waits until the switch is back on or a direct path appears.
The choice is remembered on that device and never syncs to your other
devices.

A long desktop list scrolls with the **Manage › Linked devices** page, so
every retained installation — online, offline or older — and its history and
unlink action is reached by scrolling the page.

On Android, choose **Share to Koru** from another app's share sheet for a URL,
text, image, document or several files; on iOS, choose Koru from the share
sheet the same way. The destination picker leads with a **Recent** section —
the last three workspaces you shared into, so one tap saves there again — with
the full profile-and-workspace picker below it. Each item's name is editable
before saving, and each can carry an optional note that lands as the saved
file's note (on iOS the name and note fields are on the destination sheet the
app shows when a share still needs one). Each item is saved into the chosen
workspace and appears under **Files** in the **Docs** tab, beside anything
filed there from the desktop. Saved items are Store content, so they reach a
linked desktop the way everything else does. If one item of a multi-item share
cannot be read, the whole share is undone rather than partly saved.

**A file can carry one note** — an ordinary Koru document attached to it. A
file row whose file has a note shows a note icon to the right of the name; tap
it and the note opens like any other document, and back returns to the list. A
file without one gets **Add note** in its row's menu — long-press the row on
Android, the context menu on iOS — which creates the note and opens it. A note
never appears as a row of its own, and trashing the file trashes the note with
it.

## Global search

Press `Ctrl+K` in Koru, click the magnifying glass in the caption, or press
`Ctrl+Shift+K` anywhere on the machine — Windows and macOS both. On a Mac the
chord really is Control, not Command: a global shortcut has to dodge the
*system's* chords, and ⌘⇧K is far likelier to be taken than ⌃⇧K, so this is
the one place Koru's Ctrl does not become Cmd. The global shortcut opens a dedicated
search window. Drag the small rail above the query to reposition it; Koru
remembers that location on this computer. Drag its top or bottom edge to
increase its height; Koru remembers that height too. The in-app entries open a
panel over your current window, shrinking to fit smaller windows. It is the same
Launcher a new tab shows: see *The Launcher* below.
Each result's selection box includes its title, location and matching excerpt.
Clicking outside either search closes
it. If Koru is waiting in the notification area, the shortcut opens only search;
workspace windows stay hidden until you choose a result. On Windows, a left
click on the tray icon brings back the workspace window you used last, and
opens search only when no window is open; the menu is on the right button. Global search always
has one selected Store profile. Click the profile control at the bottom left,
or press `Ctrl+Alt+P`, to open the same profile picker used
by Koru. It opens upward over the results and shows each Store profile's name,
with the current profile in bold. Store profiles are not folder-registry rows,
so they never show a remove ✕. Results include only active workspaces
owned by that profile: workspace and document names, document text, tasks,
headings, and labelled properties. Search remembers the selected profile for
the current process session; if it is no longer available, Search selects the
first available Store profile. A profile with no eligible workspaces remains
selectable and safely shows no results.
Choosing a Store profile in Koru also makes it the profile a plain launch opens
next time. A plain click switches the current window; `Ctrl+click` explicitly
opens the selected profile in another window and keeps this one open. Saving an
older profile window's layout does not replace that most recent selection.
If Koru Store cannot be started, or the Koru app needed for a result is missing,
Search stays open and shows a warm warning banner instead of silently doing
nothing or claiming there were no results.
Type **`#`** followed by a letter or two and Search offers the tags you have,
most-used first, with the number of blocks carrying each. Pick one with the
arrow keys and `Enter`, or click it, and the word you were typing becomes the
whole tag — `#fun/home` — with a space after it. `Escape` closes the list and
changes nothing. Case and accents do not matter (`#CAF` finds `#café`), and a
`/` narrows to a branch: `#fun/h` offers the children of `fun` rather than
anything containing those letters. The list only ever offers tags that exist.

A tag in a search is a **filter on the block**, not a word to find: `Hello #fun`
finds lines that read *Hello* **and** carry `#fun`, and `#fun` on its own finds
everything under it, `#fun/home` included. Type a second `#` for a second
filter.

**Type `/` to filter by an attribute.** A `/` at the start of a word opens a
list of everything the workspaces in scope can be filtered on — *Color*, *Due*,
*Priority*, and every attribute your workspace has defined itself — narrowed as
you keep typing (`/pri` leaves *Priority*). Pick one with the arrow keys and
`Enter`, or click it.

What happens next follows the attribute's **type**, not its name:

- **A list attribute** — *Priority*, *Color*, or a workspace's own — offers its
  values straight away: `/priority ` shows *low, medium, high, urgent*, and
  choosing one writes `/priority high` into the box.
- **A word or a number** is typed into the box itself; the panel names what it
  wants. On a number, `>` and `<` compare: `/effort >3` finds everything above
  three, `/effort 3` exactly three. A value with a space in it takes quotes:
  `/notes "two words"`.
- **A date** — *Due*, or any attribute your workspace declared as a date —
  opens **the calendar**: the same month grid, the same phrase box and the same
  keys as the due picker in a document, so `2w`, `+3d`, `friday 17:30` and
  `sept 10` all work here too. `PgUp`/`PgDn` change month, the arrows move a day
  and a week, and `Enter` or a click names the day.

  A day on its own is not a filter, though — *before* it and *after* it are
  different questions — so the panel then slides across and asks **Before /
  After / Within 24 hours**. Pick one with the arrows and `Enter`, or click it.
  *Before* excludes the day itself and *After* includes it, so the two never
  overlap; *Within 24 hours* is the day and nothing after it.

  **Say the side yourself and the question is skipped.** Type `/due:after ` and
  the calendar opens already knowing which half you mean, so choosing a day
  commits on the spot. `/due:before ` and `/due:between ` do the same.

  Whatever you pick is written back into the box as text — `/due:after
  2026-09-10` — so you can read it, edit it by hand and run it again, and it
  comes back with the query in *Recent searches*.

  A due window covers deadlines set **with and without a time**: *August 30* and
  *August 30, 5 pm* are stored differently, and one `/due` filter asks about
  both.

  You can still write the whole thing yourself — `/due:before 2026-09-10`. The
  calendar only appears while the date is *empty*, so `Escape` and then type;
  clicking back into a date you have already written does not cover it either.

`Escape` closes the list — or the calendar — and changes nothing; a click
anywhere outside does the same. While either is open the arrow keys move it and
not the results, so the thing `Enter` would have opened stays where it was. The
calendar takes every key while it is up, which is what lets you type a phrase
into it; `Backspace` on an empty phrase box hands the key back and takes the
`/due` apart again.

**`/task` finds tasks.** It is the one filter with nothing to choose: a task
is a task, so `call /task` finds every task that reads *call*, wherever it
lives. `/task_state open` narrows that to the ones still open, and
`/task_state completed` to the ones finished. They compose with everything
else, so `/task /priority high /due:before 2026-10-01` is a question you can
ask in the box.

A filter and a search compose: `quarterly /priority high #fun` finds blocks that
read *quarterly*, are marked high priority, and carry `#fun`. The filter text is
not searched for — it is lifted out of the query — and because it stays visible
in the box you can edit it and run it again. A `/` that does not begin a word,
or one whose name is not an attribute, is ordinary text: `10/28` and `/tmp` are
searched for as written.

Archived and softly deleted workspaces stay out of ordinary results. If an
active global search finds nothing, **Search archived workspaces** appears when
there are archived workspaces to search; it keeps the query and searches only
those archives. Softly deleted workspaces remain excluded.

`Ctrl+K` and the caption button begin by searching only the workspace in that
window. Its empty state and recents are scoped there too, so opening an ordinary
in-app result stays in the same window. If the workspace has no match, choose
**Search this profile** to keep the query and widen that search to every active
workspace owned by the current profile. `Ctrl+Shift+K` starts in this
profile-wide scope.

An empty search shows pinned documents as a horizontal row (title only when
that pin shows its title), what you can start, what you opened lately, and
recent searches. In the search window you reach from anywhere, the arrows walk
pins, recent documents and recent searches. Recent searches are one list for
this computer, whichever workspace or profile they were made in.
A query joins the recent-search list only after you open one of its results;
merely typing private text does not add it to history. A document- or workspace-title
match uses two lines: the matching title is highlighted, followed by its
profile/workspace path. Matches inside a document use three lines: title,
profile/workspace path, and the highlighted matching snippet. The first line is
always the containing document's title, not a repetition of the matched
paragraph. Search does not
repeat an internal field label that is already apparent from those lines. Every
term required by a multi-word search is highlighted, including repeated
occurrences in the visible snippet. Terms may be split between one result's
workspace/document path and its matching paragraph: `Roadmap down` can find a
paragraph containing **down** in the **Roadmap** workspace, with both locations
highlighted. Search never combines separate paragraphs to manufacture a match.
Common spelling mistakes are tolerated: `hould` and `shoudl` can find
**should**, while exact matches remain above fuzzy ones. Very short terms are
left literal to avoid noisy results. The active result is an inset rounded card;
selection no longer paints a full-width band.
Heading matches appear before ordinary paragraph matches. A widened or
standalone search uses the same ranking across every workspace, without
preferring the workspace you currently have open. Long lines end in an
ellipsis. The search box has a rounded
outline concentric with the search window and no separating divider. Its caret
ends on the text baseline. It supports the same selection, word movement,
clipboard, and undo behavior as Koru's other text prompts. The search box and
keyboard footer stay fixed while results between them scroll with the wheel,
trackpad, or scrollbar. As you type, the last complete result page stays in
place until the next page is ready, so the list does not flash through an empty
state. The footer says **Searching…** during that brief handoff; those retained
rows cannot be opened until they match the current input.
`Ctrl+Backspace` removes the word before the caret, just as it does in Koru's
other text prompts.
Use `Up`/`Down` or the mouse to focus a result, and `Enter` or a single click to
open it. A workspace-scoped in-app result opens in that same
window; `Shift+Enter` puts it beside the page you are on, in a split. File results use the same MIME-aware icons as Explore; opening one
switches Explore to Files, selects it, and scrolls its row into view without
launching an external application. After widening to profile-wide scope, another workspace follows the
routing described below. Switching the footer profile control searches that profile
instead. `Ctrl+Enter` or `Ctrl+click` opens the selected result in a new window
without switching the source window. Opening a result also **shows it in the
library**: every collapsed branch above the document is unfolded and the tree
scrolls the row into view, so a page found by searching can be found again by
looking. Enter does not
clear the query; after an in-app result opens, the next `Ctrl+K` restores the
same search. Closing and reopening search during the same Koru session also
restores the current query and focused result in memory, including loading later
result pages when needed. The result is checked against the refreshed search
page before it becomes active. This state is not written to collaborative
content or added to recent-query history unless a result is opened. The separate
document preview pane and multi-result selection are
not part of this release; each row carries the context needed to decide before
opening. `Esc` closes a menu first, returns from a preview-labelled Help or
Feedback screen, clears the query, then closes
search. When current pages have no matches, an in-app search can first choose
**Search this profile**. A profile-wide search with no active-workspace matches can
choose **Search archived workspaces** when any exist. Choose **Search deleted
pages** to include page Trash in the current workspace/global scope. Deleted
results open Trash with the recoverable item selected. A result reuses the most
recently active Koru window for that profile — switching workspace in place when
needed — and brings it forward. Only `Ctrl+Enter` / `Ctrl+click` starts a new
window; if no window of that profile is open, Koru launches one.
Paragraph matches land in the middle
of the document viewport so their surrounding context remains visible. The
matched authored text flashes briefly and the caret lands immediately before
it, ready to type at the match. The flash is a local navigation cue only: it
clears on interaction and is never saved or shared with collaborators. Search
icons follow the app's **Icon style**; keyboard names in the footer are text,
so they remain readable with every UI font.

The header controls are ordered **Filter**, **Sort**, and **More**. The profile
control stays at the bottom left. It is a single-choice access scope, not an
exclusion: changing it immediately replaces the result list with searches over
only that profile's workspaces. **The profile you choose is remembered on this
machine** — by Koru and by the global overlay alike, and across quitting either
one, so it does not have to be chosen again after an update or a restart.
Workspace filters are temporary exclusions for this search session and do not
change membership, permissions, or collaborative data.
`Ctrl+F` shows or hides the filter row; hiding it resets the exclusions.
`Ctrl+Alt+P` opens the profile selector while search already has focus, and
`Ctrl+O` opens sorting. Sort choices are **Relevance**, **Last modified**, and
**Last used workspace**. Search **opens on Last modified**, so the most recently
changed pages come first and the best word match decides ties; the sort control
always names the order in use, and is highlighted once you choose something
other than the default. “Last modified” means when this installation last
observed different searchable content, not an authored or shared modification
date — and it is what puts a relative age (`2h ago`) beside each result.
“Last used workspace” is based on machine-local navigation. The selected
sort remains active when search is closed and reopened during the current Koru
session. The search header contains the query, filter control and sort control;
there is no More menu or Help/Feedback preview. Search uses Koru's current theme,
font roles, and global density;
there is no separate search appearance preference.
Rest an intentional hover on an icon-only control for 400 ms to see its tooltip.
It fades and settles toward the control over 100 ms; moving away fades it over
75 ms. After one tooltip has appeared, adjacent controls explain themselves
immediately for 300 ms. Keyboard focus shows the same explanation immediately.
The main-window magnifying glass identifies itself as **Search — Ctrl+K**.

If the system has already assigned `Ctrl+Shift+K` to another app, Koru falls
through to `Ctrl+Alt+Space`, then `Ctrl+Shift+O`. **Whichever
it ended up with is written beside *Open Launcher* in the agent's right-click menu** —
that is the place to look, because a released Koru has no console to print it
to. `Ctrl+K` always works while Koru is focused.

### The Launcher

`Ctrl+T`, the `+` beside the tabs and `Ctrl+K` all show the same thing: a search
box, and under it everything you can start or go back to. `Ctrl+T` and `+` show
it as a tab. `Ctrl+K` and `Ctrl+Shift+F` show it as a panel over the page you
are on.

**With nothing typed** it shows:

- your **pinned** pages;
- **New**: Document, Chat, Task, Bot, Shell and Agent terminal. `Alt+D`,
  `Alt+C`, `Alt+T`, `Alt+B`, `Alt+S` and `Alt+A` start them from the keyboard. A
  kind this copy of Koru does not include is left out;
- **Recent**: the last five things you opened in this workspace, of every kind —
  pages, canvases, task lists, tasks, chats, Bots, settings pages and terminals.
  Going back to a tab that is already open does not count, and neither does Koru
  reopening your tabs when it starts;
- your recent searches in this workspace.

**Clear** beside *Recent* empties it for the whole profile, in every workspace
and every window, together with *Recent* in the sidebar's Home and in the
taskbar menu. Your other profiles keep theirs. The list is kept on this computer
only.

**Type and it becomes a search.** Running terminals whose name matches come
first, then projects (`Enter` shows the project in **Projects**), then what is in
the workspace, then commands and settings pages — type
*appearance* and `Enter` opens that page of Settings. Below them the words
themselves can become something:

- **New task** saves a task to your Inbox, or to the list you chose as the
  default. A date at the end is understood: *Call the bank tomorrow* becomes a
  task called *Call the bank*, due tomorrow. You stay where you are, and a
  message offers **Open** and **Undo**. Undo removes the task only while nobody
  has changed it since.
- **New document** makes a page with that title and opens it.
- **Ask** opens a chat and sends the question. If the chat cannot start, the
  words stay in its message box.

`Alt+T`, `Alt+D` and `Alt+C` do the same from the keyboard.

Words used that way are not kept as a search. `Ctrl+K` otherwise brings back the
last search, selected, so typing replaces it.

**Paste a picture, files or more than a line of text** and it stands in the search box as one
object, with what you can make from it below: a chat about it, a document or a
task with it, or, for pictures and files, files in your workspace. What you type
beside it is a note: the title of the document or task, or the question in the
chat. A chat without a note waits for your words. `Alt+F` saves pictures and
files to your workspace files; the other shortcuts stay the same. A single line
goes into the box as words, unless it is longer than 280 characters. `Esc` or the
× takes the object out again. Nothing is saved until you choose, and if saving fails
it is still there.

`Enter` opens in this window, `Shift+Enter` in a split beside the page, and
`Ctrl+Enter` in a window of its own. `Esc` clears the words first and then closes
the panel.

#### From anywhere on the computer

`Ctrl+Shift+K` opens the same Launcher over whatever you are doing, also when
Koru's window is hidden or closed. It looks in all your workspaces. **New items
go to** names the workspace that gets what you make; choose another one there.

`Enter` on a result opens it in Koru. `Ctrl+Enter` opens it in a window of its
own, and so does a new page, chat, shell or agent terminal.

- **A task** is saved and the Launcher closes at once. A message at the foot of
  the screen says where the task went, with **Open** and **Undo**. It never takes
  the keyboard from the app you are in. If Koru is still starting, the message
  says that the task is saved on this computer and will appear in Tasks when Koru
  is ready. You do not have to do anything. `Ctrl+Enter` saves the task and opens
  it in a small window.
- **A document with a title** keeps the Launcher open until it is saved, even when
  you click into another app. `Esc` stops waiting.
- **A question** opens a chat and is sent. If the chat never opened, the question
  is the first row the next time you open the Launcher, under **Not sent**:
  `Enter` tries again, `Delete` or the × throws it away.

On macOS and Linux the Launcher says itself that a task was saved, and then
closes.

### A window of its own

A document, a task, a chat, a shell and an agent terminal can each have a window
to themselves. If Koru was hidden it stays hidden: only that window appears.

**Dock in Koru**, in the window's title bar, moves what it holds into the main
window as a tab. Your other tabs stay as they were. A chat brings along what you
typed and did not send, and Koru asks first if the main window has other unsent
text in the same chat. A shell keeps running; what it has already printed and a
command you have not run yet do not come along. The button is there while the
window holds one tab. If you closed the main window, it opens again with the tabs
it had.

A task's window shows its title and checkbox, its list, date and priority, which
you change by clicking them, and its notes.

When you close the last window you can see, Koru does what **Settings** says
about closing: it quits, or it keeps running in the notification area.

### Words inside pictures, PDFs and text files

The **Files** heading's **…** menu always offers **OCR Settings**, with **On**
or **Off** once this computer's status is available. It opens Settings at
**Recognize text and images in PDFs**, where you can turn recognition on or off.
Opening this link does not change the setting or start a download.

Any picture or PDF you put in Koru can be found by the words inside it, not
only by its name — a photographed receipt called `IMG_2041.jpg`, a scanned
contract, a screenshot pasted into a page. You do nothing to make a file
findable: add it the way you always do, and search the way you always do.

**Everything is read on this computer.** Nothing a file contains is sent
anywhere to be read, and reading never needs a network. The words then travel
with the workspace, to the devices it already goes to, so another computer
finds the file too without reading it again — even before it has downloaded
the file itself.

**Some things are read straight away, with nothing to download**: a PDF that
contains real text (most PDFs made by a program rather than a scanner), and a
`.txt`, `.md`, `.csv` or `.html` file. They are usually findable a moment
after they are added. An `.html` file is read without its markup.

Some PDFs draw letters as shapes instead of storing text. Those pages need
OCR too, even though they look like an ordinary typed document.

**Pictures and scanned pages need a one-time download** of the part of Koru
that reads them — about 26 MB, asked once per computer, and never downloaded
without asking. Koru offers it where you are when it first matters:

- **In search**, when the workspaces you are searching hold pictures or
  scanned PDFs that have not been read. One quiet line sits below the results
  — *"12 pictures and scanned PDFs can be found by the words in them.
  One-time download, 26 MB."* — or, when the search found nothing, directly
  below *No results*, saying they have not been read yet. It carries **Turn
  on** and **Not now**. The number counts only the workspaces being searched.
  The size is the real size of the download. `Tab` from the results reaches
  the two buttons; `Enter` or `Space` presses one, and `Esc` leaves the line
  without clearing your search.
- **When an import finishes** and brought pictures or PDFs, its summary gains
  the same line, with the same two buttons.

Adding or pasting a single picture never interrupts you with a question.

**Turn on** shows the download's progress, with **Stop**; if it stops or
fails, **Try again** carries on from where it was. When it finishes, Koru reads
the pictures and scanned pages already in your workspaces, smallest first, and
then everything you add; a file you add now is read before an older backlog.
Reading runs in a separate, low-priority program, so it stays out of the way
of your typing.

**Not now** is an answer Koru keeps: the line leaves search on this computer.
It comes back once, after the next import that brings pictures or PDFs —
adding or pasting files never brings it back. Until then a search for a word
that is only in a scan simply finds nothing. You can turn reading on yourself
at any time in **Settings → Editor → Recognize text and images in PDFs**, without
waiting to be asked. If this computer is offline when the line would appear,
it says that it *needs a one-time download* and that Koru will offer it when
you are online.

**What a result looks like.** A picture inside a document is a result for that
document, as typed text would be. Its excerpt starts with a small muted picture
mark, so words that were read are never mistaken for words somebody typed; the
picture's name follows the mark only if you gave it one. A screen reader says
*words read from a picture*. Picking the result opens the document, scrolls
the picture into view, selects it and flashes its frame for about a second. A
file is a result of its own, with its icon and name; a PDF of more than one
page starts its excerpt with the page, *Page 3 · …*. Picking it switches
Explore to **Files** with the file selected, as picking a file by its name
does; open it and go to that page. Words read from a picture or a file rank
below a matching title, heading or sentence somebody wrote.

All the words of a search must be on the same page of a PDF, or in the same
picture: `termination notice` does not find a PDF that says *termination* on
page 2 and *notice* on page 39.

**Inside one document.** `Ctrl+F` in a document also finds the words read from
its pictures. Each time the word appears in a picture counts as one match, in
the order the pictures sit on the page. Landing on one scrolls the picture into
view and flashes its frame for about a second, as a search result does; no
words are highlighted, because they are in the picture rather than in your
text. **Replace** steps past a picture's match and **Replace all** leaves it
alone. A picture pasted a moment ago is found once it has been read; if it is
not found yet, close find and open it again.

**Copy a picture's words.** Right-click a picture that has been read and choose
**Copy text** to put its words on the clipboard as plain text. The item appears
only when there are words to copy. A screen reader is given the same words as
the picture's description, *Text in picture: ...*, up to the first 500
characters. All of this happens on your computer; nothing is sent anywhere.

**While a lot is being read** — after a large import, say — search finds what
has been read already, and below the results it says how much is left:
*"Still reading 1,240 of 8,300 pictures and PDFs."* A search that finds
nothing in the meantime says that instead of *No results*, and adds *Results
appear as they are read.* A scanned PDF becomes findable a few dozen pages at a
time. Files whose contents are not on this computer — added on another device
and not downloaded here — are not fetched only to be read; search and Settings
say how many there are.

**Long files.** The first 200 pages of a scanned PDF are read, and a PDF with
real text up to 2,000 pages, so one very long scan never holds up everything
else. A file that stopped at that limit offers **Read all pages** in its
right-click menu under **Files**: the rest of that file is read, behind anything
newly added, and the other devices find the later pages too.

The Files menu offers **Re-scan** to recognize a picture or PDF again. A file
that stopped at the page limit also offers **Read all pages** to continue the
existing reading. **Read again** remains available for pictures in documents
and failed items in Settings; it repeats automatic extraction.

To investigate missing words, right-click one file in **Files** and choose
**View extracted text**. It opens a tab named **ocr:filename**. Select and copy
text in the tab, or choose **Refresh** to load the latest reading. Beside Edit
and Refresh, **Save reading to file…** exports the generated reading and its
per-page diagnostics to an `.ocr.txt` file. These options are available to
everyone; no debug setting is required.

In the text tab, choose **Edit**, fix the text, and **Save**. Corrections persist,
sync with the workspace, and replace generated text in search. They apply to
references to the same file bytes in that workspace. Re-scanning preserves them;
**Reset to OCR** returns search to the latest generated text. Original files are
unchanged. **Cancel** discards an unsaved draft. The tab keeps a draft open if a
save fails and asks you to save or cancel before closing.

If devices save different corrections while offline, both versions are retained.
Use **Next saved version** to review them, then edit and save the version you want
to keep. A stale save is refused; **Refresh** loads the current versions while
keeping your draft. Saving after that resolves those versions with your draft.

**Re-scan** renders and recognizes every PDF page, bypassing its embedded text
layer and replacing the generated reading. Saved corrections survive. It is
offered for supported pictures and PDFs when their
bytes and an enabled reader are available here, with no request already waiting.
The request survives restarting Koru. PDFs are processed in small windows,
yielding to newly imported files between windows; memory and time limits still
apply. Originals are unchanged. Decorative graphics can also trigger automatic
OCR so that small screenshots and outlined letters beside typed text are read.
Failed or timed-out pages are reported as failures, rather than empty pages.

To repeat reading across the workspace, open the **Files** heading’s **…**
menu and choose **Re-scan OCR for all files**. It queues every eligible file
in that workspace, regardless of selection, and reports how many were queued,
skipped or could not be queued. Reading continues in the background. Trashed
files are excluded; identical files share one reading. Items already waiting,
not available on this computer, or not offering **Read again** are skipped.
This repeats automatic text extraction and OCR detection, using the same
background windows as **Read again**. It does not force OCR. Re-scan is offered
when OCR is available and on; **OCR Settings** remains visible in either state.

**What is read, and what is not.** Pictures in PNG, JPEG, GIF, WebP, BMP and
TIFF, inside documents or under **Files**; PDFs; and `.txt`, `.md`, `.csv` and
`.html` files. The reader reads Latin-script languages, Chinese and Japanese.
**Arabic and other scripts are not read yet**, and iPhone photos saved as HEIC
are not read; those are found by their name. Handwriting is not promised:
whatever is read of it is findable. A photograph with no words in it is simply
read as having none — that is not an error. A password-protected or damaged
file is found by its name only, and listed under *Could not be read*. Words
that were misread show in the excerpt as they were read; they cannot be
corrected by hand.

**Settings → Editor → Recognize text and images in PDFs** is where reading lives on
this computer. Before the download it reads *Not downloaded · 26 MB*, with
**Turn on**. If that action is unavailable, the status explains why: download
information is still pending, could not be retrieved or verified, the computer
is offline, or this build has no supported reader. For unavailable download
information, reopen Settings later to try again. Once it is on, it says how many
items were read and how many
could not be, and which languages and kinds of file are read. Below it are two
lists:

- **Could not be read**: each item with its reason, **Show** to go to where it
  lives, and **Read again** where trying once more could help.
- **Partly read**: files that stopped at the page limit, with how far each
  got and **Read all pages**. A file leaves the list when it is finished.

**Turn off** stops reading pictures and scanned pages and keeps the download:
what was already read stays findable, PDFs with real text and text files are
still read, and pictures added meanwhile wait. Nothing offers to turn it back
on; **Turn on** in the same place does, with nothing to download again.
**Remove** takes the download off this computer; what has already been read
stays findable then too. On a computer where reading pictures is not
available the row says so plainly, and why.

Deleting a file permanently removes its words from search, on every device.

The magnifying-glass status icon at the bottom right reports local indexing
state; it uses the accent colour while work is queued, running, or needs
attention. Click it to open diagnostics. The panel shows the current workspace's
generation, pending changes, live/deleted fragment counts, last success/error,
and successful document work with total, projection, and SQLite write time,
fragment/node/dependency counts, changed-node and partition counts, generation,
mode, and completion time. The panel also reports whether the local typo
vocabulary is ready, plus active-term, tree-node, inactive-node, and build-time
counters. It initially shows the three most recent documents; choose **Show
more** for additional history. A newly indexed document is moved
to the top, including when its publication also repaired the workspace.
**Index this workspace** pauses or resumes background indexing on this device
only. Pausing keeps the last complete results available; turning it back on
schedules a catch-up. Neither the index nor this setting is stored in the shared
profile folder.

When closing the final window, choose whether Koru should stay available in the
background or quit, and optionally remember the choice. Koru Agent owns the one
notification-area icon: its menu can open Search, restore every Koru window,
open the window for one named workspace, say which build this is, check for
updates, or fully quit the agent.

## The window

The taskbar and Alt+Tab title identify the profile: ordinary windows use
**Koru — Profile**, global search uses **Koru Search — Profile**, and a popped-out
document uses **Document — Profile**. If the profile or document is renamed in
another collaborating window, open titles update when that change arrives.

A window holds **tabs**, in the same row as the minimise, maximise and close
buttons. It opens on a welcome tab showing what you had open recently, and every
tab closes. **Closing the last one leaves a New tab**, and so does *Close All
Tabs*; the window stays until you close it with its own **✕**. Closing the tab you
are looking at takes you **back to the tab you were in before it** — the trail
of what you actually visited — not to whichever tab happens to sit beside it.

Down the left is the **sidebar** — `Ctrl+Shift+E`, or the sidebar button
that says *Hide sidebar* / *Show sidebar* when you point at it. It runs the
full height of the window and pushes everything else to the right. At its
top is a lane with the Koru mark, **Search** and the sidebar button; under
it a vertical rail with your **workspaces** first, a **…** under them, then
the **apps** —
Documents, Files, Tasks and the rest the build shows (`Alt+1`…`Alt+8` switch them by
place: `Alt+1` is the top view, `Alt+2` the next;
drag an icon up or down to put it where you want it, or with the rail
focused by F6 press `Ctrl+Shift+↑`/`↓`, and Esc while dragging puts it back;
the shortcuts go with the place, so moving Chats to the top makes it `Alt+1`;
the order is remembered on this computer);
then that app's own navigation. Press a workspace square to switch to it.
The **…** under the squares opens the workspace menu: switch workspace,
create or import one, or open Manage.
Right-click a workspace row for its management actions. Help, Settings and
your Profile stay at the bottom of the rail. The **?** opens help: what is new in
this build, the full changelog, **Send feedback**, **Star us on GitHub**
(Koru's repository, in your browser), and Koru's website and socials.
Hide the sidebar and the lane's buttons fold into the title bar's left end;
`Ctrl+Alt+W` still opens the workspace switcher and `Ctrl+Alt+P` opens Profiles.
`F6` walks the keyboard over the visible chrome, including the lane and rail;
the arrows move within
each, Enter presses, Escape returns to the page.

Use a workspace row's **Pin to rail** control to keep it one click away.
The rail shows up to five saved pins in your order, the open one drawn
selected where it stands; switching does not move them. A workspace you open
that is not pinned is shown after them, and keeps that place when you switch
to a pinned one, until you open another unpinned workspace. New pins are
capped at five;
additional saved pins received from another device or restored from Archive
remain saved and available in the workspace menu. Unpinning is always available.
Pin choices sync; their order stays on this computer. Drag a pinned square,
or focus it with F6 and press `Ctrl+Shift+↑`/`↓`, to change that order.
Any pinned square can be dragged, the open one too. Escape cancels a drag. A pending pin has a
progress mark; if its listing needs repair, **Try again** remains in the menu.

In a short window, **More views** (`⋯`) opens the apps that no longer fit on
the rail. The active app remains visible, and `Alt+1`…`Alt+8` still count the
saved order, including folded apps. An active app temporarily shown out of
its saved position cannot be dragged; `Ctrl+Shift+↑` moves it into the visible
part of the saved order. Workspace controls, Help and your Profile stay visible.

A new Profile is created together with its first workspace. Opening a Profile
uses a healthy workspace already on this device when one is available. If
content is still arriving, Koru shows a waiting page with **Cancel** instead
of creating an empty replacement. A damaged or unreadable workspace offers
recovery; it is not treated as an empty Profile.

**A Profile can be empty.** Archiving, trashing or moving its last workspace
leaves it with none: the Workspace menu says *This profile has no workspaces*
where the rows would be, the window shows the same line with **New
workspace**, and nothing is created for you — opening the Profile again,
restarting Koru or a change arriving from another device leaves it empty
until you make a workspace. If a local removal stops, **Resume removal**
continues it and **Keep this profile** keeps what remains; Keep does not
restore workspaces already in Trash. A hosted Profile deletion offers
**Finish removal** because that Profile has already been deleted from Koru
Cloud.

**Unassigned workspaces.** A workspace that was moved into, or created in, a
Profile while that Profile was being deleted is kept, not deleted. It appears
in an **Unassigned (from deleted Profile)** group at the top of the Workspace
menu and on every Profile's Manage page. **Move to…** puts it in one of your
Profiles; **Restore Profile** brings its deleted Profile back with everything
that deletion moved to Trash. A workspace another device placed under a
Profile this device has not received yet sits in the same group as *Its
Profile has not arrived yet* and moves into place by itself when it does.

**A Profile deleted on another device.** When another of your devices deletes
a Profile you have open here, this window settles the same way a deletion
made here does: its workspaces are in the Trash, you are moved to another
Profile — or, if it was your last one, to the workspace setup modal — and a notice
says the Profile was deleted on another device. The deletion is listed under
**Deleted profiles** here as well, so **Restore** works from whichever device
you are at. Nothing is created in its place.

In the desktop **Documents** list, a document's chosen color tints its outline
icon. A priority flag (Urgent, High, Medium or Low) appears after the icon and
before the title, using the same color as the priority picker. Custom emoji
icons keep their original colors. Clearing priority removes the flag.

### With a screen reader

On Windows, **Narrator and NVDA can find their way around Koru** — the window
and which workspace you are in, the Explore column and every document in it,
the tabs, the caption's buttons, and a menu while one is open. Nothing extra
has to be switched on, and there is no separate accessible mode: it is the same
window, described.

The route to a document with no pointer is the one you would use anyway:
`Ctrl+Shift+E` opens the column and puts the keyboard in it, the arrows walk
the tree — each row read with its title, its place in the list and how deep it
sits — and **Enter** opens the one you are on. Two documents with the same name
are told apart by the tool, not by their title. `Escape` gives the keyboard
back to the document.

**The document you opened is described too.** Move into the body and you land
in a paragraph rather than at the page's edge. Each paragraph is an edit field:
the reader reads its text, the arrows move by character, `Ctrl` and the arrows
move by word, `Down` and `Up` move by visual line and on into the next
paragraph, `Shift` and the arrows select, typing replaces exactly what is
selected, and `Ctrl+Z` and `Ctrl+Shift+Z` undo and redo. Reading continues past
the bottom of the window and the page follows. A screen reader can move the
caret and select text; **it cannot write** — every edit is a real key press, the
same as for everybody else. A date or a link chip is read out after the sentence
it sits in, with the words the chip shows; it cannot be opened from a screen
reader yet.

**You can ask whether your work is saved.** Walk the chrome and you will find a
**Save status** group, just before the page. Its first item answers for the
document in front of you — *Saved.*, *Saving…*, *Kept on this device.*,
*Read-only.*, or one of the two that say something went wrong. It is silent
until you ask. If saving actually fails, or recovers, you are told **once**, and
ordinary typing and saving say nothing at all. This asks about *this computer's*
storage; it says nothing about whether another device has your change yet.

**Setting Koru up.** The first window a new person sees is described as well —
*Welcome to Koru* and the setup card, with every field, every swatch (by its
color's name), every emoji and every error. Tab walks it, Enter presses, and the whole
account-free route can be completed without a pointer. An account is never
required.

**What is not there yet.** Dialogs other than menus announce that they are there
without describing what is in them. A window split into two panes offers the
tabs and the document of the pane you are in. A document open in another tab is
not described until you switch to it. Search results, the Koru AI column, the
Trash, Settings and the tasks page are named and not yet described. Nothing is
saying anything on macOS, iOS or Linux yet.

**And this has not been listened to.** All of the above is built and checked by
machine, but nobody has yet worked through it with Narrator or NVDA end to end.
If something reads wrongly, is silent where it should speak, or speaks where it
should be quiet, that is worth telling us — it is not a thing you are doing
wrong.

| | |
| --- | --- |
| `Ctrl+T`, or the tab strip **+** | a new tab: search, start something, or go back to something recent |
| `Ctrl+N` | a new window, on a new tab |
| `Ctrl+W` | close this one — not a pinned tab; unpin or right-click Close |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | the next tab, or the previous |
| `Ctrl+Shift+T` | reopen the tab closed last (a document or a terminal; this window only) |
| `Ctrl+1` … `Ctrl+9` | the workspace in that position down the rail |

**Open tabs stay when you switch workspace.** Every document you have open remains in the strip, whichever workspace it belongs to. **Selecting a tab only changes the page** — it does not move the active workspace or the Explore pane. To land Explore on the page under a tab, use **`Ctrl+Shift+E`** or right-click the tab → **Reveal in Explore View** (same chord): that switches to the tab's home workspace if needed, focuses the tree, and scrolls the file into view.

**In Explore:** a single click opens a document in the current tab. Ctrl+click (or Shift+click) builds a multi-selection; right-click then offers **Open in new tab** (one tab each) and **Open in new window** (the whole set in one window).

**Right-click any tab to pin it** — a document, a task list, the Trash, a terminal, Settings. Pinned tabs sit on the left, show the page icon (and the title if you ask), and stay at the front of the strip. **A pinned tab keeps what it shows** — clicking another page in the pane, or a link on the pin, never replaces it, and a pinned task list stays on its list: choosing another list in the Tasks column opens it beside the pin. Pins come back after a restart, except Settings, Feedback, a version comparison, Socials and a run's pages, which stay pinned until you quit. Unpin from the tab menu or *Remove from this list* on the Jump List. If pins are open, Welcome is not auto-opened. **Welcome**, at the bottom of a new tab, selects the Welcome tab, or brings it back when it is closed. Settings controls whether pins show a title: selecting an option updates all open pins and sets the default for new pins. Each pin can override that choice until an option is selected again. Opening a page from search prefers a window that already has that tab.

**Workspace tabs** (Settings → Appearance → Interface, under *Pinned tabs*) decides what happens to your tabs when you switch workspace. **Shared**, the default, keeps every open tab as you switch. **Per workspace** gives each workspace its own tabs: the ones you had open are put aside when you leave a workspace and come back when you return, and a workspace you have not opened this way starts on a new tab. Pinned tabs stay in every workspace either way. With a split view, it is the column you are working in that changes; the other columns stay.

**The `+` and `Ctrl+T` open a new tab**, which is the Launcher: search the
workspace, start something new, or go back to something recent. What you choose
takes the new tab's place. A row of tabs has one new tab: when one is already
open, `+` and `Ctrl+T` bring it to the front as you left it. Opening one creates
nothing, and a new tab is not brought back when Koru restarts. **Import…** and **Welcome** are at its bottom.

`Enter` on a new tab, or **Document**, gives a blank page ready to type in — the
caret opens on the first line, which shows a *Title* placeholder until you
name it, so the first thing you type is the page's name. **Nothing is saved
until you start typing**: the page appears in the library the moment you write
the first character, wherever on it the caret is. **It appears directly below
the page you made it from**, at the same level of nesting — not at the bottom of the library,
which in a workspace of a hundred documents is nowhere near where you were
working. With no page to be next to — a welcome tab, an empty workspace — it goes
to the end. Change your mind and `Escape` closes the tab as if nothing had
happened — no empty document is left behind.

**Drag a tab sideways to reorder it.** It comes with you and leaves its place
empty behind it; once you have carried it over half of a neighbour, that
neighbour slides back into the gap. Change your mind mid-drag and the same half
a tab the other way puts it back. Let go and it drops in. **When there are too many tabs to fit**, the
strip scrolls sideways — use the wheel over the tabs, or drag the thin bar that
appears under them while the pointer is there. **A tab's ✕ appears when you
point at it**, so the strip is labels until you want to close something.
**Clicking a document in the pane opens it in this tab**, replacing what was
there. If that page is already open, that tab comes forward instead. A pin is
left alone: the page opens in your last unpinned tab, or a new one if you have
none. From a chat tab, the document opens in a new tab and the chat stays open.
Right-click (or the row `…`) offers **Open in new tab** and **Open in new
window**. **Clicking a
document pill** follows the link in this tab the same way, unless this tab is
pinned — then the link opens in a new unpinned tab (or focuses one that already
has it).

**`Alt+←` goes back to where you were, `Alt+→` forward again** (on macOS `⌘[`
and `⌘]`, because `⌥←` is word-left in every text field on that platform) — and so do the
two thumb buttons on a mouse, if yours has them. Following a document pill,
clicking something in the explore column, switching tabs and following a pill
into another workspace are all places you can come back from, and you land on
the row and the scroll position you left, not just the document. Going back and
then somewhere new drops the way you originally
came, the way a browser does. A document you have since deleted is stepped over
rather than stopping the walk. The trail is per window and lasts as long as the
window does; it is not carried across a restart.

**Pop a document tab out into its own window.** Drag the tab up or down off the
strip — about twenty pixels — and it tears loose: a pop-out marker follows the
pointer to say releasing will open a window. Let go, and the document moves to a
window of its own (still the same document, still the same undo history — type
in either and both follow). Or right-click the tab and choose **Move to New
Window**. Only
a document tab can be popped out; a welcome tab cannot.

**Split a window into panes.** Carry a torn-loose tab to an edge of the view —
the outer quarter of any side — and a tinted preview shows the pane a drop
would make: left, right, above or below. The middle of the view does nothing,
so an ordinary drop is always there; in a corner, the nearer edge wins. Let go
and the window splits: each pane has its own tab strip and its own `+`, the
hairline between them drags to resize (panes never go below 400 × 200), and
closing a pane's last tab closes the pane, not the window. Closing the window's
last tab leaves a New Tab, and closing that New Tab does nothing. **The wheel moves the
pane under the pointer**, so it does not keep scrolling the pane you last
clicked. Typing still goes to the pane you clicked, not the one you are hovering
— a pointer resting over the other half of a split cannot take your
keystrokes. **Dragging onto
another Koru window works the same way** — its edges preview the split, its
tab strip shows a marker where the tab will land, and the drop moves the tab
there instead of opening a new window. You can also drag a page straight out
of the library into any of these places.

**Right-click a tab for a menu**: Close, Close Other Tabs (`Ctrl+Shift+W`), Close Tabs to the
Left, Close Tabs to the Right, Close All Tabs, and — below a divider — **Move to
split**, with Up, Right, Down and Left, and Move to New Window. The closing verbs are grouped together; the one row that *keeps* the
tab sits apart from them. *Close All Tabs* means *start again* and leaves you on
a fresh new tab; it is dimmed when only one tab is open, because starting
again where you already are does nothing you can see. An item with nothing to do
is dimmed — Move to split on a pane's only tab, Move to New Window
on a welcome tab, Close Tabs to the Left on the first one. The menu opens under
the pointer and clamps inside the window; click an item to run it, or click away
(or press `Esc`) to dismiss. Drive it from the keyboard too: `↑`/`↓` move the
highlight (skipping the dimmed item, wrapping around) and `Enter` chooses.

The side panes stay hidden until you ask:

| | |
| --- | --- |
| `Ctrl+Shift+E` | **Explore** — focus the tree on this tab's document (may switch workspace). Click the arrow beside something to expand it |
| `Ctrl+Shift+J` | **Koru AI pane** — opens the shared chat from the right, replacing Context when it is open, with the current document shown as a removable pill above the composer |
| `Ctrl+J` | **Context** — comments, assets, tasks and threads for whatever the current tab is showing, on the right. The icon at the right of the document title does the same |
| `Alt+1` … `Alt+8` | the view in that place down the Explore column's rail, top first — Documents, Files, Tasks… in the default order, whatever order you drag them into; opens the column if it is closed. Hover an icon for its name and shortcut. **On a Mac `⌃⌘1` … `⌃⌘8`**, because Option with a digit types a character there (`¡`, `™`, `£` on a US keyboard) |

**Drag a list to move it.** The Lists section on the tasks rail reorders the
way the document tree does: press a row, move it, and the rows under it slide
out of the way; let go and the order is kept for every window and every
device. A press that does not move is still just a press — it opens the list,
as it always did.

**One column, three modes.** The row of icons at the top of the column switches
what it is showing: your **documents**, your **files**, or your **tasks**. It is
one piece of furniture rather than three panels, so nothing moves when you swap
between them, and each mode remembers where you were in it — what you had
collapsed, where you had scrolled. The mode you were last in is the one you come
back to next time you open Koru.

The explore column lists your **documents**, nested the way you filed them. It
deliberately does *not* list a document's paragraphs — that is the document's
text, which you read in the document, and one long one would bury everything
else.

For now it does not list images, tables or code blocks either. Each of those
earned a row once, and the column filled with structure that made the documents
harder to find rather than easier; they come back when there is somewhere useful
for them to take you. A document filed *inside* one of them still appears, at the
level of the document it belongs to.

**Clicking a document takes you to it**, in a tab. If it is already open nothing
jumps.

**The two arrows in the `LIBRARY` heading fold and unfold the whole tree** — the
first shuts everything with something inside it, the second opens all of it. Both
reach the whole library, not just the part you can see, so unfolding one document
does not reveal a branch still spread out underneath it.

**What you have collapsed stays collapsed**, including across a restart and
across switching workspaces and back. It is remembered per workspace, and
anything you collapsed and then deleted is forgotten with it.

**Drag a document to move it.** Press on a document row and hold for a moment
and the pointer becomes a grab hand; move it and the row lifts and follows
while the rows around it slide fluidly out of the way, the way a tab does. The
whole subtree comes with it — collapsed or not, everything under the document
travels — though a document that was open **folds up for the move** and opens
again once it lands, so you are dragging the row, not the whole branch.
**Resting on a collapsed document springs it open** so you can drop
into it, descending level by level as you hover each child. Let go and it drops,
and **Ctrl+Z undoes the whole drag in one step.** A press that barely moves is
still a click: it opens the document
the way it always did, and until that hold elapses the cursor stays the ordinary
arrow — the grab hand is an affordance you ask for, not one every row advertises.

Where you drop decides what happens:

- on the **top quarter** of a row → it lands *before* it, as a sibling;
- on the **bottom quarter** → *after* it (and after its children);
- on the **middle** of another document → it *nests*, becoming that document's
  last child. A shut document you nest into opens up so you can see it landed.

Drag past the top or bottom of the column and the list **auto-scrolls** toward
where you are headed; the closer to the edge, the faster.

**Ctrl+click picks more than one.** Each Ctrl+click adds a document to (or
removes it from) a selection, and the next drag carries the lot together — they
land as a contiguous run where you drop, in the order they were in. A plain
click clears the selection and acts on the one row, the way it did before.

Only documents can be dragged, and only documents can have something dropped
into them.

**A name too long for the column is cut with an ellipsis**, so a row never runs
out past its edge. There is no tooltip for the rest of it yet; widening the
window is the way to read it.

**Walk the tree with the keys.** `Ctrl+Shift+E` puts the keyboard on the row you
already have open — opening the pane first if it was shut, and **putting you
back in the tree if it was already open**, so it works from the middle of typing
without reaching for the mouse. Press it again from the tree and the pane shuts,
so it is still a toggle. `↑`/`↓` move; `→` opens a row, or steps into
one that is already open; `←` shuts a row, or — from inside a branch — folds the
whole branch and lands on the row that contains it, so pressing it repeatedly
walks you out to the top. **Nothing opens until you press `Enter`**, which opens
the row you are on and gives the keyboard back to the document. `Escape` gives
it back without opening anything, and so does clicking anywhere outside the
pane. Typing always reaches the document, even while the arrows belong to the
tree.

**`F2` renames.** Point at a row in the tree and press it to rename that
document — the tab comes forward if it was not already showing. Away from the
tree, `F2` renames whatever document you are looking at. Inside a document you
can also just type over the first line, which *is* the name.

**Drag the pane's right edge to resize it**, between 180 and 500 pixels wide.
The cursor becomes a double arrow when you are over the edge, and the width in
pixels follows the edge while you drag so you can hit a number you want. The width is
remembered **per workspace**, so a workspace of deeply nested documents can have
a wide pane while another keeps a narrow one, and both come back that way. On a
window too narrow to honour it, the pane gives way rather than squeezing the
document — and the width you chose is still there when the window is wide again.

The content settles when you let go rather than following the drag. That is
deliberate: relaying a long document costs real time, and doing it for every
pixel of a drag would make the whole window stutter.

**Ask Koru AI from its own pane.** Press `Ctrl+Shift+J`. The pane opens
from the right, replaces Context when it is open, carries a left-side divider,
and can be dragged from 400 to 900 logical pixels wide.
Its open state and chosen width survive restart.

**Open a document in a chat.** The `…` at the right end of a document's title
row (where a sparkle used to be) opens a small menu; **Open in chat** opens a
new chat in a split beside the document, with the document already a chip in
the composer, as typing `@` and picking it would. Type your question and send:
the chip gives the chat the document. The title controls stay anchored to row 0
rather than floating beside later paragraphs.

**Choose the model in the chat.** **New chat**, and every other way a chat
opens, goes straight to the chat: the greeting, and the composer with its
chips and workspace access. While the model chip reads **Choose a model**,
the approval mode is hidden and **Dictate** and **Send** are disabled.
Hover over either button to see **Select a model first**. You can still type
a draft and press `Enter` to open the model picker. Your draft stays in the
composer. The model picker shows your local agents down its
left side, one icon each — Claude, OpenCode, Kimi, Grok, Codex,
Antigravity and Devin, in the order set on Agent runtimes and less any you have
turned off — on the same colour as the window's own left rail, and a **+** at
the foot of that
column, which opens **Settings → Coding → Agent runtimes**; the selected
agent's models sit beside them under
their own names, one line each, and a **Search models…** box above the
list. Typing searches the models of every agent in the left column, not only
the selected one: what it finds is listed under each agent's icon and name, in
the column's order, and an agent with nothing found is left out. Every word
must match a model's name, its id, its group, its description or its agent's
name, so adding an agent's name keeps the search to that agent. Clearing the box, or clicking an
agent's icon, shows that agent's list again. A model found under another agent
is chosen as from that agent's own list, so it switches the chat's agent only
while the chat has no message yet. The pointer is the usual arrow everywhere in the
picker except the search box. The list keeps the picker's size and scrolls
when there is more than fits. The ↻ at the end of the search box asks the agent
for its list again — after you connect a new provider in OpenCode, say.
OpenCode lists free models and providers it detects automatically. With
OpenCode 2, search results show the provider beside the model name so you
can tell which service will handle the chat. Once a
chat has its first message it stays with its agent, so the picker drops the
row of agents (and ☆ and +) and lists only that agent's models; the search
looks only there too. **You can switch to another of that agent's models**:
pick it, and it applies from your next message — a reply that is still
running keeps its model — and a line in the chat, *Switched to <model>*,
marks where it changed. The effort levels and Fast follow the new model. The
agent's **Default** row can't be picked once the chat has begun; to go back to
the agent's default, or to use a different agent, start a new chat. If your
Koru agent service is older, the model stays the one the chat started with. An agent that marks some of its
models as older ends its list with **Legacy models**, and how many there
are: click it, or press Enter on it, to show them in the list under it, and
again to hide them (Right and Left do the same from the keyboard); a search
finds them too, marked *Legacy*. At the foot of the picker you choose how
hard the model thinks: a strip shows each effort level the model offers,
with the current one raised; pick the level the readout marks as the
model's default to go back to it. You can change the level at any time; the
new level applies from your next message, and if a reply is running Koru
says so and that reply keeps its level. (With an older Koru agent service the
level stays the one the chat started with.) Under the strip, **⚡ Fast** (Claude Code's on the
models that support it, Codex's *Fast* service tier) and **1M context**
appear when the model offers them, and the line at the end says the effort
in use, for example *Effort: High (default)*. Fast can change at any time
and applies from your next message; **1M context** is chosen before the
first message. Choosing a model leaves the picker open —
the ✓ moves to it and the effort strip and toggles become that model's —
so you can set them right after; a click outside the picker, or Esc, closes
it. The picker works from the keyboard
too: type to search, Up and Down to pick, Enter to choose, Tab to move between
the search box, the agents, the list, the effort strip and the toggles,
Left and Right to move the level on the strip, Space or Enter to flip a
toggle, Esc to clear the search or close.

In an open chat, the model mark at the left of the model chip opens the
**Context window** panel. Its ring, token counts and progress bar show the
latest used and limit pair when the agent reports both values. Otherwise the
panel says the usage is unavailable. The panel can still show the
last reported input tokens and the total tokens processed across replies;
these are different from the current context window. Click the mark again,
click outside, or press Esc to close the panel.
The ring follows the latest report from the agent. After reopening Koru, the
last reported pair for that reply appears if the chat still uses the same
model. Older replies without a stored report remain unavailable until the
agent sends another pair. Starting a new reply waits for its own report.

When you scroll up in a chat, a round ↓ button appears above the message
box; click it, or press `Ctrl+End`, to jump to the newest message and keep
following a reply as it arrives. If you have typed something, `Ctrl+End`
moves to the end of your text instead. After you store a reply as a Koru
document, click **Open** at the end of the confirmation to open the new
document in a tab.

Some agents send short status messages that are not part of their answer —
Devin, for example, reports a hook on your computer that failed. These show
as a small grey line above that answer and stay with the chat. A reply that
shows a picture from a file on your computer — a `file:///…` link or a full
path to a PNG, JPEG, GIF, WebP or BMP file — shows the picture itself; if the
file isn't there, you see its description instead.

**Favorite models.** Hover a model and a ☆ appears at the end of its row;
click it to make the model a favorite (★, shown whether or not you hover),
and click again to take it away. With at least one favorite, a **★
Favorites** entry heads the picker's left column: it lists your favorites
from every agent, each beside its agent's icon, and choosing one switches the
chat to that agent and model. With favorites, the picker opens on this
list; with none, it opens on your chat's agent. Favorites follow you to your other computers,
like your theme. An agent you turn off on Agent runtimes keeps its
favorites, hidden until you turn it back on.

Picking a model only sets it: the chip
names it, and you can still choose the working folder or change your mind.
The chat is made when you send its first message, which then goes into it —
so a new chat you leave without writing anything never appears in **Chats**.
Pasting a picture also makes the chat, because the picture is stored with it.
If the chat cannot be made, your message comes back to the composer and the
line above it says why. Whatever you pick is remembered: the next new chat
opens on it, as it did before. Until a chat has a message, it can still
change agent.

The provider setup page — the **Koru AI**, OpenAI and **On this device —
Ollama** cards with **Save & start chat** — is not shown for now: no menu,
button or setting opens it, and **Open Koru AI setup…** opens a new chat
instead. While it is hidden, an OpenAI key cannot be entered or replaced from
Koru, and an Ollama model cannot be pulled from Koru; a key saved earlier keeps
working, and models installed with Ollama itself are listed.

On a Koru AI chat, a lightbulb next to the composer turns
thinking on or off for the next send. While the model is thinking, a
**Thinking…** drawer can be expanded; after the answer it collapses to
**Reasoning**. Reloading the chat keeps the answer and drops the thoughts.

For supported OpenAI models, a globe button appears immediately left of the
model control. Turn it on to let the next replies in this chat use OpenAI web
search; the choice is sticky for this window until you turn it off or choose a
model that cannot search. Search calls can add provider charges beyond token
usage. While a search is active and no answer text has arrived, the response
says **Searching the web…**. Cited pages appear afterward in a wrapped
**Sources:** row; click a source title to open its HTTPS page. Sources are saved
with the response and return when the chat is reopened.

**Send a picture to a local agent.** In a chat with a local agent (Claude,
OpenCode, Codex and the others), paste a screenshot with `Ctrl+V`: it appears as
a thumbnail above the text, dimmed while Koru stores it, with a × to take it
out. Send, and the agent gets it — as a picture when it can see pictures,
otherwise told where the file is, with one line under the turn saying so. A
message may be the picture alone; one message carries up to 10 attachments and
50 MB in all, each at most 20 MB. The picture stays on its message after a
reload or a restart: it is kept with the chat on this computer, never in Koru
Cloud, and deleting the chat deletes it. An OpenAI, Ollama or Koru AI chat says
that pictures go to local agents only.

**Send a file.** Copy files in Explorer or Finder and paste them into the
chat: a PDF, a Word, Excel or PowerPoint file, an OpenDocument or EPUB, RTF,
an MP4 or MOV, text, Markdown, CSV, JSON and the like, or source code. Each
shows as a one-line chip with its icon and name, and the agent is told where it
is. Click a sent file tile to open a preview over the Koru window. Plain text
and source code appear there, with **Save as…** to keep a copy. PDFs, Office
files and other types without an in-app preview offer **Save as…** and
**Open externally**. Source code is shown as text in Koru, so a script never
runs from the chat. Any other type — an `.exe`, a `.zip` — is refused, with one
line naming it, and a file that only claims an allowed type is refused when
Koru stores it. Pasting files is not available on Linux yet.

**Paste more than a line of text** into a chat with a local agent or a Bot and it
stands above your message as **Pasted text.txt** instead of filling the box. Click
it to read it, or × to take it out. The agent reads it with your message.
`Ctrl+Shift+V` puts the text into the message itself. What you type always stays
in the message, and in other chats a pasted text does too.

**Look at a picture closely.** Click a picture on a message, or in the strip
above the text, and it opens over the whole window — at its own size when it
fits, fitted when it does not — in the same view a diagram opens in: zoom with
`−` and `+`, `Ctrl`+wheel or `Ctrl+=`/`Ctrl+-`, `0` for its own size, drag or
wheel to move around, double-click to switch between its own size and fitted.
*Open in external app* on its toolbar opens it in Photos or whatever your system
uses for pictures. `Esc`, the `×`, or a click on the dimmed window closes it.
A screen reader hears the picture's name and size, the zoom, and the buttons.

Long conversations use the same thin overlay scrollbar as documents: its
wider invisible gutter pages when clicked, the thumb drags without jumping,
hover or drag strengthens its colour, and the pointer becomes the vertical
resize cursor over the gutter. Opening an existing chat starts at its end once;
streaming and later relayouts do not keep it pinned there. Sending a question
moves that new user card to the top of the conversation exactly once. The
response then grows below it without pulling you away if you scroll elsewhere.
When a short response finishes, Koru retains the blank tail below it instead of
clamping the conversation back to the bottom, so the submitted question stays
where the send placed it. Sending the next question replaces that anchor.
Press `Alt+Up` to jump from the composer to your newest question and continue
toward older questions. In the workspace, the chord enters any visible AI pane
even if the document or Explore last held focus;
`Alt+Down` walks forward again, and one step past the newest question returns
the caret to the composer.

Messages above the chat composer have a **Dismiss message** (×) button.
Click it, or press Shift+Tab from the composer and then Enter or Space.
Dismissal leaves your draft and any running request unchanged. A new request
can show the same notice again; different notices still appear normally.

The composer shows the open document and attachments as removable context
chips inside the message box. Use **+ → Recent** to insert a recent document
or **+ → Koru context** to open the same document picker as `@`. The band wraps
up to three lines and then scrolls. When you send from a workspace or mention
another workspace's document, Koru grants the needed workspace before it sends
the message. A refused grant leaves the draft and its attachments in place.
**+ → Upload or add files** opens the file picker directly; after choosing a
file, choose whether to add it to the current workspace or attach a reference.
**+ → Add folder** opens the folder picker directly and attaches the selected
folder as context. To import a file into the current workspace, use **+ →
Upload or add files** and choose **Add to workspace** after selecting it.

Type `@` to find a document or a task by name. A selected task links to its
place in the document; when you send it to AI, the containing document supplies
context. The picker opens above the message box with recent documents. If this
window has no recent documents, it lists documents in the current workspace.
Its footer names the search scope. Press `Ctrl+Space` while it is open to search
your other workspaces too.

On a chat with a local agent, the send button carries the agent's current
approval mode: its color and icon identify the mode, and its chevron appears
on hover or keyboard focus. The chevron opens a list above the composer with
each mode's name, explanation and a check on the current one. The menu footer
says the choice applies to this chat; **Change default** opens **Settings →
Coding → Agent runtimes**. The chevron remains available when Send is
disabled. While Stop shows, the chevron is hidden. Claude Code offers **Ask
first** (its default: it asks before every change), **Accept edits** (it edits
files without asking, and still asks before commands), **Plan** (it reads and
plans, and changes nothing until you approve the plan), **Auto** (Claude
decides which actions need you) and **Full access** (it runs everything without
asking). Codex offers **Ask for approval** (the default), **Approve for me**
(Codex edits in the chat's folder and its reviewer decides anything that needs
more) and **Full access** (no sandbox at all); OpenCode offers **Build** and
**Plan**. Full access is shown in the warning color. `Shift+Tab` in the
composer steps to the next mode, which the send button then shows; it never steps
to Full access, which you choose only from the list. The mode is the chat's: a
change inside a chat applies to that chat only, and a new chat starts from the
**default permission** you set on **Settings → Coding → Agent runtimes** —
Manual (the agent's asking mode) until you choose otherwise. A mode chosen while a reply is running
applies to your next message, and the note beside the send button says so. When the
agent leaves a mode by itself — Claude after you approve its plan — the send button
follows. Whatever the mode, the agent asks for permission with its own choices,
on a card in the reply. A proposed change waits on a card with **Approve** and
**Deny**. In the agent's work above a reply, a change to a file shows the
file's path over its added and removed lines; the path is a link. Clicking it
opens the file in its usual editor when it is text or source — Markdown,
plain text, JSON, TOML, YAML, Rust, TypeScript and the like — and otherwise
shows it selected in Explorer or Finder, so a script or a program is never
started by a click; a file that is gone since shows the nearest folder that is
still there. A path the agent gave relative to its folder is found in the
chat's working folder. When an agent opens a
picture — a PNG, JPEG, GIF, WebP or BMP file — open that step to see the
picture itself under the file's name; Koru shows it straight from the file,
so if the file has since been moved or deleted the step shows just its name. The
composer toolbar keeps the plus and available web-search controls against its left edge,
and the model control and send button at its right edge. The send action is an arrow inside the
composer; it is disabled while the composer is empty and becomes a stop control
during an active response. Pressing `Esc` twice does the same as the stop
control: the first press shows *Press Esc again to stop* above the composer,
and a second press within about a second and a half stops the response,
whatever the composer holds.

**Write the next message while a reply is still running.** Press `Enter` (or
the send button, which reads **Queue** while a reply runs and you have typed
something, and **Stop** when the composer is empty) and the message is queued:
the composer clears for the next one, and the message waits in a **pending**
card above the composer, one line each, with everything it carries — document
chips, quotes and attachments. When the reply finishes, the first queued
message is sent, then the next after its reply, and so on. If you stop a reply,
or it fails, the queue pauses and says *Queue paused · Send next*: **Send next**
sends the first one, and so does sending a message yourself. A queued message
the chat would not take goes back to the front of the queue rather than into
the composer. The card header shows the queue count and folds or unfolds its
rows. Each queued message has three actions: **Edit** puts it back in
the composer (anything you were typing takes its place in the queue),
**Remove ×** drops it, and **Steer** sends it into the running reply right now.
With an empty composer and queued messages, `Enter` steers the first queued
message.
With Codex and Claude, Steer hands your text to the agent mid-reply and the
reply carries on with it; your message moves up under your question, above the
reply's work and answer, and stays there when you reopen the chat. With every other agent — and for a message with attachments or
document chips, which a reply cannot take mid-way — Steer *stops the reply,
then sends* the message, without pausing the rest of the queue. The queue
belongs to its chat, so another chat shows its own, and it lives only in this
window: closing or reloading the window empties it.

**Private chat** keeps agents and connected assistants from listing,
searching, or reading a conversation. For now a new private chat cannot be
started from the composer; a chat that is already private stays private.
You still see it everywhere in Koru, including ordinary search, and the chat's
own agent can still read the conversation it is answering. An incognito marker
in the history row shows that the chat is private.
New chats are public to tools until you turn this setting on; a branch starts
with its source chat's current setting and can then be changed independently.
A pending change offers the same session-only action beside **Approve** and
**Deny**. Tool use appears inside
the turn where it happened, immediately before the corresponding assistant
response, as a compact activity row. A document tool includes the current
document title resolved through Store; its stable id, not the title, is kept in
AI audit storage. Expand a row for status and result-size details. Failed rows
show the bounded public error reported by the tool when expanded.
A completed tool row includes its execution time in seconds after the tool name;
time spent waiting for manual approval is excluded.
A change waiting for approval expands automatically so its decisions are
visible without another click, and remains in that turn after completion. The
live three-dot pulse follows any tool rows for that attempt while Koru waits for
the first response text. It stops as soon as text arrives or the attempt ends;
an idle chat does not keep animating. Each completed assistant response shows a
quiet token-usage line underneath when the provider reported usage. The same
line returns after reopening the chat; unavailable usage is left blank rather
than estimated. Markdown tables in responses use the same presentation as
document tables: headers are bold, columns follow their content, delimiter
alignment is honored, and inline emphasis, code, and links are rendered inside
cells. A Codex file citation in an answer appears as a source or file link
with its filename. When a bot links to a local image by its full path,
click the link text or **Open link** on its hover card to see the image in
Koru's viewer. The card also lets you copy the file path. Clicking a local
file citation opens Koru's file preview. You can read plain text files there,
while other file types offer Save As and Open externally. If Koru cannot
load the available-workspace catalog, the composer access popover reports that
failure instead of presenting an empty list; restart the local stack and try
again. An empty list with no failure means this profile currently contains no
workspaces.

For debugging, start the stack with `KORU_AI_PAYLOAD_DEBUG=1`. AI Settings then
shows a system-prompt override for that window, and the server logs the complete
provider-neutral request JSON before conversion plus one terminal response JSON
record. On Windows, `run-all --ai` also mirrors both marked lines into its
terminal. Those records include authored chat/document content and provider
output, but never the provider credential; leave
the switch off outside a trusted development session.

A new chat opens on a short greeting with the Koru logo beside it, both at
the title size, and the composer in the middle. The message box has generous
inner spacing and a soft shadow; at the bottom of an active chat, the shadow
stays clear of the window edge. The +, model and permission
menus open below the composer when they fit. Once the first message is sent,
the composer moves to the bottom and those menus open above it. Bot chats
with routine runs or other activity also keep the composer at the bottom,
even before you send a message. The `@`, `/`
and `$` pickers always open above the composer. In the
composer, `Up` on its first line brings back the messages you sent in this chat,
newest first; keep pressing `Up` to go further back. Each comes back with the
caret at its start and with its document chips and quotes. `Down` on its last
line walks forward again, back to whatever you were typing, and `Esc` takes you
straight back to it. A message you steered into a reply is in the list; one
still waiting in the queue is not.

**Use an agent skill or command.** In an agent chat, type `$` to list its
skills, or `/` to list its commands and skills. The list opens as soon as you
type the trigger; placeholder rows appear while the agent's list loads, and
an empty list says when nothing matches. Keep typing to narrow the list.
`Enter` or `Tab` picks an entry and it becomes a chip in your message; `Esc`
closes the list and leaves the trigger as text, and `Backspace` removes a chip
whole. Send as usual: the agent is told exactly which skill or command you
meant. A message with a skill waits for a running reply to finish before it
is sent. With a provider that has no local agent, `$` and `/` are characters.

**Dictate a message.** Click the microphone beside the send button, or press
`Ctrl+Shift+D` (hold it, or press once if you set dictation to toggle). The
bottom of the message box shows a moving level, a timer, ✕ and ■. Your words
appear where the cursor is, in a lighter colour while Koru is still
recognising them. Press ■, Esc, Enter or `Ctrl+Shift+D` to stop: the last
words are finished and stay in the box, and you send as usual. Press ✕ to
throw away what you just dictated; anything you typed before stays. Typing a
key, or clicking in the message box, also stops the recording; that key or
click is not typed. Dictation runs on your device; the first time, Koru asks
you to set up voice input and download the model.

To change the microphone, rest the pointer on the microphone button and click
the small arrow that appears beside it. Pick a device from the list —
**Default** follows your system's choice — or turn **Hold to record** on or
off. The bar at the top of the list moves with what the microphone hears, so
you can check you picked the right one; the microphone is only open while the
list is. These are the same settings as in Settings → Voice. If the microphone
you chose is unplugged, Koru uses the default until it is back.

The **1 space** chip under the message box shows how many of this
profile's workspaces the chat may read; click it to choose them. The list
shows only the workspaces of the profile you are in. With more than five, type in **Filter
workspaces** to narrow the list; drag the bar at the list's edge, or scroll,
to see the rest.

**When an agent asks you questions.** A local agent (Codex, Claude Code) can
stop and ask you something. Its questions appear as a card in its reply, and
the chat shows the amber *needs you* dot until you answer. Each question lists
the agent's options — its recommended one first. Pick one, or type your own
answer under *Other…*; anything secret is typed into a box that hides it.
Press **Submit** once every question has an answer, or **Skip** to tell the
agent you'd rather not say. Tab moves through the card and Enter chooses. A
message you send meanwhile waits in the queue until the reply ends.
Afterwards the card shows what you answered (secrets as *(hidden)*), and it
still does when you reopen the chat.

Codex sometimes asks and finishes its reply straight away. Its card stays open
after the reply ends: when you press **Submit**, your answers go to Codex as
your next message and it carries on in a new reply (which counts like any
message you send). **Skip** sends nothing. If you type a different message
instead, the card reads *Passed over* and can no longer be answered. `Enter` sends
and `Ctrl+Shift+Enter` (or `Cmd+Shift+Enter` on macOS) inserts a newline. It
grows to eight lines and then scrolls inside itself, independently of the
conversation. Embedded questions include the active document by stable
identity only after Koru has received a durable Store acknowledgement, so the
answer sees the saved revision rather
than an older snapshot. **Chats** shows the left column's Chats view with this
chat selected (see *Finding a chat again*) and **New chat** starts another
thread. Closing the pane stops its background
polling. The same durable chats open in chat tabs too. Neither shows the
chat's title above the conversation —
its tab and the Chats list name it. To rename a chat, rename it in the Chats
list (see *Finding a chat again*).

To ask about part of an answer, select it — drag across it, double-click a
word, or hold `Shift` with the arrow keys. An **Add to chat** button appears
just above the selection; click it, or press `Ctrl+L` (`⌘L` on a Mac). The
passage goes into your message as a quote, the start of it shown in quotation
marks, and the cursor moves to a new line under it so you can write what you
want to ask. Add as many quotes as you like, each followed by its own comment;
they are sent in that order, each quote as a Markdown blockquote right before
what you wrote about it. Remove a quote with Backspace, like a document chip.
A message you queue while a reply is running keeps its quotes, and your sent
message shows them with a bar beside the quoted lines.

**A chat opens in a tab.** A row of the Chats view, a chat result in search
and a chat link inside a document all open the chat as a tab, or bring forward
the tab already showing it. A `koru://chat/…` link opened from another app,
and a chat result in Koru Agent's search overlay, do the same in the Koru
window you used last, scrolled to the linked passage; when no Koru window is
open, Koru opens one first. Koru AI used to have a window of its own,
`koru-ai-chat`, with the `Ctrl+Shift+I` shortcut, a row in Koru Agent's menu
and an *AI Chat* task in the taskbar; that window was retired on 2026-11-03,
and every chat it showed is in Koru.

Typing `/usage` sends it to the agent like any other message, and whatever it
answers appears in the reply. Settings can clear all chat history or clear
usage data. Deleting chat
history removes its content and AI-search results but keeps anonymous,
text-free usage and feedback totals. Clearing usage removes those totals and
feedback without deleting conversations. All three destructive actions ask
for confirmation, with Cancel selected initially.

Assistant response text selects like ordinary text across wrapped lines and
Markdown blocks. Hold `Shift` with any arrow key to extend that selection;
right-click inside it for **Copy** with its `Ctrl+C` hint or **Add to chat**
with its `Ctrl+L` hint. `Ctrl+L` adds the selection whenever the **Add to
chat** button is showing, even while you are typing in the message box.
Click any link in an answer, including one inside a table, to open it: a web
page opens in your browser, a Koru document opens in a new tab and keeps the
chat available. Alt+click a document link or a document chip in the message box
to choose a split or a new tab. A web address the answer writes out in full is
a link too. Rest the pointer on a link and a
card shows where it goes — a long address shortened in the middle — with
**Copy** to put the whole address on the clipboard
and **Open** to open it; press Escape or move away to close it.
Completed responses also offer icon actions for **Copy** (the exact Markdown),
toggleable **Good** and **Bad**, **Branch**, **Store**, and **Link**. Branch opens a new durable chat
containing the conversation through that response. Store asks for a
profile/workspace and creates a complete Koru document with a backlink to the
source response. A failed or interrupted response stays in the thread with a
safe explanation and **Retry**; retry adds a new response below it. **Link**
copies a durable link to the response block. Opening one opens the chat as a
tab, scrolls to the block, and briefly highlights it.

**Right-click Koru in the taskbar for your recent documents.** The last ten you
opened are listed under *Recent*, above *New document*; choosing one brings the
running Koru forward with that document open, or starts it there if it was not
running. An entry for a document you have since deleted does nothing.

In the agent's menu, *Open Launcher* opens the same Launcher the shortcut does,
and the shortcut this agent actually holds is written beside it: `Ctrl+Shift+K`,
or `Ctrl+Alt+Space` if the first choice was already taken. It reads the agent's
answer rather than assuming, so it can never advertise a chord that does not
work; before the answer arrives it names none.

**`Ctrl` and the ✕ hides Koru behind Koru Agent** instead of quitting it. Every
workspace window goes; click the agent icon by the clock to open Search, or
right-click it for *Open Launcher*, *Open Koru*, *Workspaces*, *Voice*,
*Advanced*, *Check for updates*, *Send feedback* and *Quit Koru Agent*.

**The *Open Launcher* row names the shortcut this agent actually holds**, not the one
it asked for. If `Ctrl+Shift+K` was already taken and it fell through to
`Ctrl+Alt+Space`, that is what the menu shows — and if every candidate was taken,
or this agent was started with `--root` and took nothing machine-wide, the row
reads *Open Launcher (no global shortcut)* rather than promising a chord that does
nothing. It is the one place you can check without guessing, which matters most
on a machine running two channels at once. The
*Workspaces* submenu starts with *New window*, which opens another window on the
workspace you used last; when Koru windows are already open, a divider and those
workspaces follow, and choosing one brings that window to the front. A workspace
is named with its profile, *Notes · Personal*.

**Advanced** holds what describes the machine. Its first line says whether the
Store is running. *Open store stats* opens its current diagnostic report, and on
Windows *Back up Store…* writes a consistent one-file backup while the Store
remains live. *Use relay* is the switch for this device, and names the relay and
whether it is reached while it is on. *Data folders* opens the *Koru root*, the
*Store folder*, *Local data* (machine-specific settings such as window geometry)
and *Remote data* (preferences Koru and the Agent share). On Windows the last two
rows say who opens `koru://` links. If the
Store executable is updated while the old Store is still running, Agent offers
to restart it; choosing **Yes** stops it gracefully, starts the new image, and
the open Koru windows reconnect. Koru itself and the Store it starts add no
second
notification-area icon. The plain ✕ still quits. Your work is saved on the
way in, so a machine shut down overnight loses nothing.

Store backups contain Koru documents and imported files. Attached local folders
and their original files stay outside the backup. After restoring a full Store
backup, add those folders again on this device; the previous Store is preserved
by the restore operation.

**Which build is this?** One row above *Quit* names it — *Koru 0.4.0 ·
build 214* — and clicking it opens that exact version's release-notes page.
A build nobody published has no page, so its row is greyed and does nothing;
the version on it is still readable, which is the point of the row. Below it,
*Check for updates* asks straight away whatever automatic checks are set to.
Both are in the menu rather than only on the Welcome tab because an agent with
every window hidden has nowhere else to answer from.

**Quitting the agent takes the Store with it, when no window is open.** The
Store draws nothing and has no icon of its own, so an agent that quit and left
it running left something behind that you had no way to see. It now asks the
Store to stop on the way out — unless a Koru window is still open, in which
case that window needs it and it stays up until you close the window and quit
the agent again.

**After an update, Koru opens a *What's new* tab.** It says which version you
are now on, and below that is everything that changed in it — the same notes as
the release page, drawn as an ordinary Koru page rather than opened in your
browser. Close it like any other tab; it does not come back.

It is a page you can read and not one you can write. Scrolling, selecting,
copying and `Ctrl+F` all work; typing does nothing, and there is no `+` in the
margin and no formatting bubble, because the page is not yours to change. It is
never saved anywhere and it is not in your workspace — closing it throws it
away, and nothing you do in it can touch your own writing.

**If no Koru window was open when the update installed**, the notice waits. You
will get the tab the next time you open Koru, however long that is.

**Send feedback in the profile menu's Help submenu opens a feedback tab.** Pick general
feedback (chosen when the tab opens), an idea, or something that isn't working, write a few words (Enter starts a new line),
optionally paste or add screenshots — hover a thumbnail and press × to take
it off — and optionally attach recent application logs as a zip. Send goes
to the people building Koru and a toast thanks you for it. Closing the tab keeps a copy for this session;
opening Feedback again restores it. The tray's **Send feedback** opens the same
form in its own window.

**Open Koru opens a window even when nothing is running.** It starts Koru on the
profile and workspace you were last in. With no Profile yet, it shows the full
workspace interface behind a centered **Set up your profile and workspace** modal.
The card is solid and the workspace behind it is dimmed and inactive. There
is no separate welcome window, marketing sidebar, or initial sign-in screen.
Nothing is created until you submit the names. Closing the window leaves
setup unfinished and shows the same modal next time.

Setup is local and needs no Cloud account. Sign in afterward through
**Manage → Koru Cloud**; use **Accounts…** there to switch held accounts.
Every local Profile remains available offline.

If the verified Google identity has no Koru account, native sign-in creates it
automatically. If the account has Profiles, select the checkboxes for those you
want to import and choose **Connect selected**. The first selected Profile opens
as soon as it is saved locally; its workspaces and documents can arrive afterward.
While waiting, Explore explains the pending synced data and still offers
**Create workspace**. On the **Manage** tab's **Koru Cloud** page, switch on
another authorized Profile under **Which profiles sync** to add it to this
device without leaving for the onboarding chooser. Peer enrollment and content continue in the background.
Connected Profiles keep their account attribution even while
identity details are unavailable.

Setting up takes **one card**: *Set up your profile and workspace*. Under
**You**, type your name; the round chip beside it shows its first letter as you
type. That one name is both yours and your first Profile's — your first Profile
is simply called *Steven*, and you can rename it later in **Manage**.
Under **First workspace**, the workspace is already called
*Personal*, with 🌱 on green: click into the name (or Tab to it) and it is
selected whole, so what you type replaces it. Click a swatch in the row of ten
colors to change the workspace's color, and an emoji in the row of ten under
it (🌱 📓 💼 🎓 🏠 🚀 🧠 🎨 📚 🎯) to change its emoji; both rows wrap onto more
lines in a narrow window rather than being cut off. Press the workspace tile
left of the name for the full picker — every emoji, and "no color" — the same
one available later from **Icon and color...**; the tile and the rows always
agree. Choosing the unset color uses the current theme's default tile surface
(white with a border in the light theme), and no swatch is ringed; an emoji
from the picker that is not one of the ten rings no emoji in the row while the
tile shows it.

Both name boxes behave like the document Find box: click to place the caret,
drag to select, and use the ordinary word-delete, clipboard, and undo
shortcuts. **Start using Koru** is available once both names hold more than
spaces; press it, or press Enter in either name box. The card then reads
*Finishing…* until your Profile and workspace are ready, and the app opens on
the Welcome tab. Your workspace holds one untitled document. If creating them is refused, the card comes back with the reason
under the swatches and everything you typed, and trying again cannot make a
second Profile. With the keyboard, Tab visits the name, the tile, the
workspace name, the swatch row and the emoji row (one stop each — the arrow
keys move between a row's swatches or emoji and Enter or Space chooses one),
then **Start using Koru**. Escape and clicking the backdrop do not dismiss
required setup. A session saved by an older version with a
separate profiles tab opens on Welcome instead; the Manage tab itself comes
back after a restart.

In the **Manage** tab, **New profile** sits under the Profiles in the nav, and
the account you are signed in with is on the **Koru Cloud** page. A local-only
Profile's page says **No online identity attached** instead of reporting a
connection failure. **New profile** opens the same setup card as the first run,
right under the page's own *New profile* heading — so the card has no title or
lead of its own, and in a narrow pane its color and emoji rows wrap to fit —
with its first label reading **Profile**: the box starts empty (placeholder
*Profile name*) and names only the new Profile, so creating a Profile there never
changes your Koru account's name.
Connect it to the signed-in Google identity, or choose **Continue offline** and
create only the local Profile and first Workspace. If you sign in with another Google
Account, existing local Profiles
stay visible and say **Connected to another account** when that exact Profile
is not authorized for the current Google identity. You can create a new Profile
for the signed-in email through the same setup card,
choose another Google Account, or continue offline. Signing in never rebinds an
existing Profile. If the account chooser names a Profile already visible on
this device, **Open local content** leaves creation and selects that Profile; a
retained removed Profile is restored before Koru switches to it. A new
connected Profile opens only after Koru has durably
created it, registered that exact Profile with the account, and saved the exact
account binding on this device. If Agent becomes unavailable after the local
Profile and Workspace are saved, Koru opens them offline instead of leaving the
creation page stuck on **Finishing...**; the account connection can be completed
later from that Profile's page in the Manage tab.

If Koru starts before the account service, the account page stays visually
stable and retries in the background after 1, 2, and 4 minutes, then at the
10-minute mark. **Try again** runs immediately without waiting for the next
automatic attempt. After 10 minutes Koru stops polling and asks you to try later
or contact support; local Profiles and **Continue offline** remain available.

A Profile's page in Manage ends with two actions that say what they do.
**Delete profile and its workspaces...** is the shared deletion: the
confirmation lists, by name, the workspaces that will move to Trash, and
after one explicit confirmation the Profile and every listed workspace move
to Trash together as one deletion, restorable for 30 days under **Deleted
profiles**. If a workspace was added or removed while the confirmation was
open, Koru refuses and shows the list again. Devices that sync the Profile
see the same deletion; a device that keeps it **Local only** is not told.
**Remove from this device...** is the device-local removal: the Profile
leaves this device's lists only and other devices keep it; its workspaces,
if it has any, move to Trash for 30 days. Neither permanently erases the
retained Profile/Workspace data or removes the hosted account. Its hosted
recovery listing remains, so signing in can show the Profile again; another
trusted device is required when no retained local copy is available.

**Restoring a deleted Profile restores that deletion.** For 30 days the
Profile is listed under **Deleted profiles** on any Profile's Manage page,
with when it was deleted and how many workspaces went with it. **Restore**
brings the Profile back together with the workspaces that deletion moved to
Trash — a workspace you had put in Trash earlier stays there, one you have
since moved to another Profile stays where you put it, and one whose 30 days
have passed is reported as no longer available rather than recreated. If you
delete your last Profile, Koru returns to the workspace with the setup modal;
the deleted content is no longer displayed. **Restore a
deleted profile or find unassigned workspaces…** there offers the same
restore, and lists any unassigned workspaces, which you can move once a
Profile exists.

Desktop native account and onboarding screens are English-only in this first release.
There is no language picker, Apple button, or email sign-in control yet; those
options are absent rather than controls that do nothing.

After the first Profile and Workspace are durable, Koru selects the Welcome tab
even when creation began in the Manage tab. It offers:

- **Customize Koru** — four quick choices, applied and saved as you click:
  **Theme** (System, Light, Dark), **Accent** (the theme's own colour and six
  others; one pick sets the light and the dark accent together), **Font**
  (System, Inter, Source Sans, Plex) and **Size** (14 to 18). **All
  settings…** opens Settings for everything else.
- **Your first five minutes** — *Make your first document* opens a new tab
  with a page to type on straight away. **set up your mic**
  starts voice setup there and then: it asks before downloading whichever
  voice model is missing, and when both are installed it says *Voice input is
  ready* and names the dictation shortcut (⌘⇧D on a Mac, Ctrl+Shift+D
  elsewhere). *Bring your documents in* has one button per import format.
  *Bring your files in* has **Choose files…**, and **turn on text
  recognition** opens that section of Settings and starts its download.
  *Access your workspace from Claude, ChatGPT, Grok and others* is for
  assistants outside Koru, and needs Koru Cloud: each of the three chips opens
  that assistant's connectors page, **Copy** takes Koru's server address
  (`https://mcp.koru.do/mcp`) for any other client, and **download the
  plugin** opens the plugin's releases page. An assistant reaches only the
  Cloud workspaces you approve when you sign in. *Set up a reminder* opens All
  Reminders, and *Let us know how it went* — **feedback form** opens the
  Feedback tab and **email** writes to `support@koru.do`.
- **Connect your devices** — shown while this computer is not signed in to
  Koru Cloud; once it is, Cloud keeps your devices in step and the section is
  gone. *Sync with Koru Cloud* leads it, with **Create free account** (1 GB),
  which opens Manage → Koru Cloud. *Another computer* opens **Link another
  device**, and so does the small QR square at the row's right; the real
  pairing code is in that window.
- **Set up your agents** — *Set up your agent runtimes*; **Manage runtimes**
  opens Settings → Agent runtimes.
- **Work with bots** — *Create your first bot*; **New bot…** opens the New bot
  dialog.
- **When you're ready to go further** — *Run an agent in a terminal* opens the
  list of agents; choosing one starts it in a new tab.
  *Manage documents over MCP* asks which agent you use — one chip each,
  Claude Code to Antigravity, and *Other* — on one line that scrolls sideways
  when it is wider than the page (the mouse wheel over it, or Tab to a chip).
  Under it is the command that registers this installation with that agent —
  the `koru-mcp` program beside Koru, with `serve --stdio` — and **Copy** at
  its right (or clicking the command) puts the whole command on the
  clipboard, ready to run in a terminal or paste into the client's settings —
  for a client outside Koru, or for Grok, Kimi and Antigravity; an agent tab
  Koru opens for Claude Code, Codex, Copilot, Qwen Code or OpenCode is given
  the server already.

Each row you complete gets a check, and the checks are kept **for this
computer**: every Profile on it sees the same ones. *n of m done* counts the
checklist, and a card stays open when everything in it is done. Tab and
Shift+Tab move through the page, Enter presses.
Reopening Welcome focuses the same tab.
**How often Koru looks for an update depends on your channel**, because that is
what a channel is: nightly checks hourly, beta every six hours, stable once a
day. It is a check rather than a notification, so a release can be up to that
long before you hear about it — *Check for updates* in the tray asks straight
away.

**Hovering the icon names the build too** — *Koru Agent 0.4.0 — stable*, and an
explicit root in place of the channel where there is one. That matters now that
several channels can be installed side by side: two identical icons by the clock
are otherwise indistinguishable. An internally built Agent adds its source branch
as well, so agents from several worktrees remain distinguishable.

**Koru reopens where you left it** — the same tabs in the same order, the same
one selected, scrolled to where you were, with the same columns open and the
window the size and place you left it, maximised if it was.

## Task lists

Inside a list, every line is a task. Click one to put the caret in it; click the
empty page below them all and the caret goes to the end of the last line, ready
to carry on. It does not make a task — a stray click should not add work to your
list.

```
      ☐ Launch referral program                    Group  1/6
  ⣿   ☐ Reward payout flow                         🔗 Terms page
  │   │                                            │
  │   └ checkbox                                   └ a pill
  └ drag grip (appears on hover)
```

`Enter` splits the line where the caret is, so the tail becomes the next task.
`Backspace` at the very start joins the line back into the one above, and the
caret lands exactly at the seam. Both carry formatting, pills **and** any
sub-tasks with them — backspacing a heading into the line above never strands
what was underneath it.

**`Enter` on a line you have not written on yet steps back out a level**, the
same as `Shift+Tab`. That is how you finish a group of sub-tasks: Enter, Enter,
and you are back at the margin without reaching for another key. On the last
line at the margin there is nowhere further to go, so nothing happens — that
line is already the empty one waiting for your next task.

Deleting everything leaves one empty line rather than a blank page, so there is
always somewhere to start typing again.

When a list is longer than the window a thin thumb appears at the right edge.
Scroll the wheel or trackpad to move, drag the thumb to jump to a spot, or click
above or below it to page up or down. Documents get the same thumb when their
paragraphs run past the bottom.

## Structure

| | |
| --- | --- |
| `Tab` / `Shift+Tab` | indent / outdent |
| `Ctrl+Shift+↑` / `↓` | move the task up or down among its siblings |
| `Ctrl+D` | delete the task; the tasks nested under it outdent one level |

Deleting a task no longer deletes its children: the children outdent into its
place, keeping their own structure, so `Ctrl+D` on a bullet with two bullets
under it leaves those two bullets as siblings. Select a child as well and it is
deleted with the selection rather than outdented.

`Alt` with the arrows used to do this too. It no longer does anything: Windows
routes `Alt`+key through the system menu and some Linux window managers claim
it, so it was never the reliable half of the pair.

Indenting makes a task the last child of the row above it. That is why you
cannot skip a level: press `Tab` twice and the second press finds nothing new to
move under. There is no rule enforcing this — it simply cannot happen.

Dragging the grip in the left margin moves a task, and dropping it on a row at a
different depth re-parents it rather than only reordering.

### Selecting several tasks

**Drag across them.** Press in one task and pull the pointer into another, and
every task from one to the other comes with it. Dragging back shrinks it again,
so overshooting costs nothing, and running off the top or the bottom keeps
selecting to that end. Release, and the selection stays for whatever you do
next. Hold the pointer near the top or bottom of a long document and the body
scrolls in that direction while the selection keeps growing.

Within a single task the same drag selects *text*, by character. It changes to
whole tasks the moment it crosses into another one, because half of one task and
half of the next is not a thing the workspace can hold.

**Shift+click extends from the previous click.** A second click in the same
paragraph extends the text selection; a click in another block takes that block
and every one between. **Ctrl+click toggles individual blocks**, so blocks that
are not beside one another can be copied, moved or deleted together. Ctrl+click
one of them again to remove only that block; a plain click starts over.

`Shift+↑` and `Shift+↓` do the same from the keyboard, taking whole tasks once
the caret runs out of line to select — so in a list of one-line tasks, the first
press takes the next one. Pressing the opposite way shrinks the selection rather
than starting a new one.

`Ctrl+D` deletes them all, and so do `Delete` and `Backspace` — the same
behaviour, whichever is nearest — and so does **Delete** in the right-click
menu, beside Cut, Copy and Paste. A selected sub-task is deleted outright; a
sub-task that only came along because its parent was selected outdents instead
of being deleted. `Tab` and `Shift+Tab` indent them, and
`Ctrl+Shift+↑` / `↓` move the block as one. A sub-task travels with its parent
rather than being moved twice, so selecting a parent and its children and
pressing `Tab` does what you would draw on paper.

Anything else — typing, `Ctrl+B`, a plain arrow — acts on the focused task and
ends the selection.

Formatting several tasks at once is not there yet.

### Where a task with no page of its own is kept

A task you write down while reading a page belongs to that page. One you think
of on its own does not — you typed it into the Tasks view, and no page was
open. Those still have to be written somewhere, so Koru keeps a document for
them, and **you never see it**: it earns no row in the sidebar, the way the
workspace's own settings document earns none. The Tasks tab is where those
tasks are, and it finds them by their being tasks rather than by opening the
document that holds them, so there is nothing there for you to keep tidy.

Hidden is not the same as walled off. The tasks in it are yours in every
ordinary way: they sync between your machines, **search finds their words** like
any other line you have written, and everything on this page — completing,
dating, a list, a right-click — works on them exactly as it does on a task
written in a page.

**A workspace can end up with more than one of these documents**, and that is
fine rather than a mistake to fix. If you were on two computers with no
connection between them and wrote a task on each, both wrote themselves one;
when the two meet, both stay and every task in them is still yours. Nothing is
merged behind your back and nothing is thrown away. New tasks then go into
whichever of them both computers agree on, so the list stops splitting — and
since neither is a row you can see, this is bookkeeping you are told about here
rather than something you would ever notice.

### Cut, copy and paste

`Ctrl+C`, `Ctrl+X`, `Ctrl+V` and `Ctrl+Shift+V`, and what they take depends on
what is selected:

| With… | they act on |
| --- | --- |
| several tasks selected | those tasks, and everything under them |
| text selected in one task | that text |
| nothing selected | the whole task you are in, and everything under it |

That last row is the useful one: put the caret in a task, `Ctrl+C`, `Ctrl+V`, and
you have a second copy of it directly below — no selecting first.

**A task always brings its sub-tasks**, however deep, whether or not you
selected them and whether or not `F4` is hiding some of them. Cutting a task
takes the whole branch, and pasting puts the whole branch back.

**Pasting over a selection replaces it** — the same thing pasting over selected
text does inside a line. So cut a block, select where it belongs, paste, and it
has moved. With nothing selected the paste lands **below the task you are in**
instead.

Either way it keeps the shape it was copied with: a parent and its sub-tasks
come back as a parent and its sub-tasks. If the task you are standing in is
empty, the paste fills it rather than leaving a blank line above itself. Bold,
highlights, pills and the tick all travel.

**So do a block's attributes.** Copy or cut a block and its due date, its tags,
its color and its priority come with it — the same four that a duplicate keeps,
so a block reached either way is the same block. Each row of a multi-row copy
keeps its *own*: two tasks with different tags do not pool them. One `Ctrl+Z`
takes the whole paste back, attributes included.

**A custom attribute travels inside its own workspace.** An attribute the
workspace defined — `Effort: Large`, say — comes across on a paste in the same
way, so a block reached by copy and a block reached by duplicate are again the
same block. Paste it into a **different** workspace and that one is dropped:
the definition that says what `Effort` is lives in the workspace it came from,
and over there the value would be a word with nothing behind it. The block, its
text and its due date, tags, color and priority all still arrive.

**A tag pasted into another workspace is recreated there by name.** Tags belong
to a workspace, so the tag itself cannot travel — the name does. Paste a
`#home` block into a workspace that already has a `#home` (or a `#Home`, which
is the same tag) and it joins that one; paste it into a workspace that has never
had one and the tag is created, parents of a `#fun/home` path included. If the
tag cannot be created — the workspace is unreachable — the block still arrives,
without that tag.

Pasting into a **code block** brings the text alone: no marks, no pills and no
attributes, because a code block holds plain text. Text copied from another
application carries no attributes either — there are none to carry — and
pastes as plain text whichever paste you use, with Windows line endings read
as ordinary ones.

**It reaches other applications.** What you copy goes to the system clipboard as
plain text — one line per task, indented with tabs, each pill spelled out as the
label it draws, and a document's headings written as `## ` — so it pastes into a
chat window or an email as something readable. Going the other way, text copied
from anywhere becomes **one task per line**, and a leading `#` stays a `#`. A single line with no newline in it goes in at the caret rather than
making a task.

**Indentation comes across as nesting.** Tabs or spaces, and it does not matter
how many of either — the block sets its own scale, so text indented two spaces,
four spaces or one tab all arrive one level deep. Whatever the lines were
relative to each other is what you get.

In a **document** it works the other way round, because a document is prose and
its lines do not nest: pasted indentation stays as the spaces and tabs you
copied, exactly where they were in the text.

Inside Koru you get everything back exactly. Leaving through the system
clipboard, plain text is the universal half; documents also write HTML Format
so Word, OneNote and Google Docs keep headings, marks and embedded pictures.

A **code block** leaves whole. In the plain text it is a fenced Markdown block
— three backticks and its language on one line, every line of the block as
written, three backticks again — so the next editor reads a code block rather
than loose lines, and pasting that text back into Koru gives the same block
with the same language. A block that itself contains three backticks gets a
longer fence, so it still ends where it should. Where Koru writes HTML Format,
the block is a `<pre><code>` element naming the language. Inside Koru, a copied
code block keeps its language wherever it lands, alone or in the middle of a
selection of paragraphs.

Ordinary `Ctrl+V` also reads that rich HTML on the way in: semantic bold,
italic, underline, strikethrough and inline-code spans become Koru marks, while
headings, lists and quotes keep their block structure. Semantic HTML links
become Koru's labelled link pills rather than losing the destination.
Formatting carried only by a source application's private CSS classes is
ignored; the stable HTML tags are the clipboard contract.

When a clipboard format advertises **`text/markdown`**, ordinary `Ctrl+V`
parses it as CommonMark. Headings, lists, quotes, bold, italic, strikethrough,
inline code, fenced code blocks, links and GFM pipe tables become the corresponding Koru
structure. Reference definitions such as `[1]: https://… "Source"` remain as
visible labelled links at the end instead of being silently consumed by the
Markdown parser. Some applications expose Markdown only as `text/plain`; Koru
recognises that only when the text has strong Markdown evidence (for example a
heading, fenced block, link/reference, list or quote). Ordinary prose stays on
the plain/rich clipboard paths.

**`Ctrl+Shift+V` pastes only the visible text.** Headings become ordinary text,
bold and other marks are dropped, and pills become the labels you saw. It does
not round-trip through the Markdown spelling sent to other applications, so an
H2 named `Plan` becomes `Plan`, not `## Plan`. Pictures are intentionally left
out. It also bypasses Markdown detection, so `**text**` stays exactly those
characters. Use ordinary `Ctrl+V` when structure and images should travel too.

**Right-click inside a document** to see Cut, Copy, Paste and Paste as plain
text with their shortcuts. The same compact formatting toolbar used for a text
selection appears above the pointer, while the command menu opens below it. If
there is not enough room below, the menu flips above the pointer and the toolbar
stacks above the menu. Right-clicking inside selected text keeps the selection;
right-clicking elsewhere on a text row moves the caret there before the menu
opens. Right-click a document pill and the menu also offers **Open**, **Open in
new tab** and **Open in new window** — the same as click, `Ctrl+click` and
`Shift+click`.

On a rendered table cell, the same context menu adds **Edit Markdown**, row
insert/delete and column insert/delete commands. The top-left table button
switches between Compact and Extended width.

`Ctrl+V` also works in the pickers — a URL pasted into the `Ctrl+Shift+L` link prompt,
a name pasted into a rename. And in a document, `Ctrl+V` pastes a picture that
is on the clipboard — a screenshot, a browser "copy image", or image file(s)
copied in Explorer — as a new image block below the line you are on (see
[Documents](#documents)).

**A paste can carry both.** Copy a Word document full of paragraphs and inline
pictures and `Ctrl+V` into a document: the paragraphs come in as text, and the
pictures are added as image blocks after them (see
[Documents](#documents)).

### Groups and zooming — being redone

A task with children is still a group in the sense that matters: indent a row
under another and it is nested, and that nesting is stored. What has gone is the
chrome around it — the `Ctrl+G` shortcut that wrapped a row in a new parent, the
level-name chip, and zooming a subtree into its own view with a breadcrumb back
out.

They are coming back in a different shape. The nesting they operated on is
untouched, so nothing you have made is lost.

## Writing

### Dictating

An empty document hints at both ways to begin: start typing normally, or press
`Ctrl+Shift+D` to dictate.

Hold `Ctrl+Shift+D` and talk. What you say appears where you were typing —
underlined and dimmed while it is still being heard — and lands as ordinary
text when you let the key go. It goes wherever a typed character would go: a
document, the dedicated global-search window, a rename prompt, the find bar,
or the embedded Koru AI composer. The caret follows the trailing edge of the
streaming words rather than staying at their insertion point. Nothing is
written while you are still speaking, so **one dictation is one undo step**:
`Ctrl+Z` takes the whole sentence back, along with whatever was selected before
you started.

The dedicated global-search window (`Ctrl+Shift+K`) hosts the same
push-to-talk session itself. It reads the same consent and
microphone/language/quality preferences as Koru and asks Agent for the same
root-qualified voice worker. A future Koru Terminal host
has the same rule: speech may insert text, but must never submit or execute it.

Dictation replaces a selection, exactly as typing does.

**A small chip says what is happening.** It appears beside what you are
dictating into and carries three things: a microphone, a word — *Starting*
while the model is loading, *Listening* once the microphone is open,
*Finishing* after you let go — and a nine-step meter that moves with your
voice, so you can tell the microphone is working before you find out from the
words. It also prints the shortcut, so somebody who reached dictation another
way learns the chord.

**Clicking the chip finishes the dictation and keeps the words.** It is the one
click that does not throw the sentence away, which is what it is there for:
press it instead of letting the key go, and what you have said is written.

A few things end a dictation without writing anything, and all of them do the
same thing — nothing is left behind:

- clicking, or pressing another key, before the words have finished arriving;
- `Esc`;
- the window losing focus, closing, or the machine going to sleep.

Half a sentence landing in something you were not looking at is worse than
losing it, so it is thrown away rather than guessed at.

**A code box takes no dictation.** Neither does a read-only document, or the
code you type in when linking a phone — that one is a credential, and it is not
something to say out loud.

Speech is recognised **on this machine**. Nothing is sent anywhere, and the
microphone is opened by a separate program that hands back words rather than
sound.

If holding a key while you talk does not suit, Settings can make it a toggle
instead: press once to start, press again to stop.

If something stops a dictation before it starts, it says so where this app says
everything else that has already happened — a message at the foot of the page,
which fades on its own. There are four it can do something about: the
microphone is not allowed, no voice model is installed, another window is
already dictating, and this installation has no voice program to run.

**Two other places tell you dictation is here**, and each of them prints the
chord rather than replacing it.

**`/dictate`** in a document starts a dictation at the caret — the same thing the
chord does, for when the chord is the part you cannot remember. The typed
`/dictate` is taken back out before the words arrive, and the row shows
`Ctrl+Shift+D` beside it. Since there is no key to let go of, finish that one by
pressing plain `Enter` or clicking the chip. Enter is consumed as the finish
gesture; it does not split the row underneath the provisional sentence.

`/voice-note` is reserved for a future durable audio attachment. It is not an
alias for dictation and is not offered until Koru can keep and play back audio.

Spoken editing commands are not guessed from ordinary words yet: saying
*period*, *new line*, or *new paragraph* currently produces transcript text.
The intended grammar keeps *dot* literal (it is too ambiguous), recognizes
language-specific punctuation commands, and applies line/paragraph commands as
structured edits appropriate to the focused surface.

And the notification area's **Voice** entry is the only place to ask when no
window is open. Before Voice is set up it holds one line, *Not set up*, with the
size of the download when it is known, then **Set up Voice…** and **Voice
settings…**. Both open **Settings** on its **Voice** page, in the Koru window
you used last, or open Koru first when no window is open. That page is where
Voice is set up and where its microphone, quality and shortcut are chosen. Once
Voice is set up, the entry says:

- **Whether a dictation is happening now**, while one is.
- **Whether this works, and with what**: *Ready*, the quality installed on this
  machine (*Compact*, *High accuracy*), and *in memory* while the model is loaded.
  A model in memory is why several hundred megabytes are in use; without it the
  next dictation pauses for a moment before it hears you. Koru releases the model
  by itself after a few minutes without dictation.
- **Shortcut:** the global Dictation chord on Windows. The Agent tries
  `Ctrl+Shift+D`, then `Ctrl+Alt+D`, then `Ctrl+Shift+M`, and shows the one it
  actually reserved. Typing into other apps stays off until you switch on
  **Dictate into other apps** in **Settings > Voice**; the existing in-Koru
  `Ctrl+Shift+D` and `/dictate` behavior is unchanged.
- **What went wrong last time, when something did** — *Koru is not allowed to
  use the microphone…* names where the switch is. Nothing is said when nothing
  has gone wrong.

Then **Start dictation**, which dictates into the app you were using, or opens
**Settings > Voice** while dictation into other apps is switched off, and
**Voice settings…**, which opens that Settings page.

Last, **Microphone ▸**: which microphone is being listened to and every one this
computer can see. Its own title carries the answer — *Microphone: Yeti Nano* —
and says *(not connected)* when the one you chose is not plugged in, so you do
not have to open it to find out. Choosing one here is the same choice as in
Settings; it brings a window back if none is open, because the choice is yours
and the window is what remembers it.

On an installation where dictation has been switched off, the entry opens on one
line saying so, and there is nothing to press.

### Formatting

| | |
| --- | --- |
| `Ctrl+B` / `Ctrl+I` / `Ctrl+U` | bold, italic, underline |
| `Ctrl+Shift+S` | strikethrough |
| `Ctrl+Shift+H` | cycle the highlight color, and off again |
| `Ctrl+L` / `Ctrl+E` / `Ctrl+R` | align the line left, centre or right |
| `Ctrl+Alt+1` … `4` | make the line a heading; `Ctrl+Alt+0` for ordinary text |
| ``Ctrl-\`` | clear all of it, colors included |

Alignment and headings apply to the whole line, not the selection — half a line
cannot be centred, and half a line cannot be a heading. Pressing the same one
twice puts the line back to normal. `Ctrl-\` deliberately leaves both alone: it
clears what is *in* the line, not what the line is.

**Headings are documents only** — a task list gets its shape from indenting, not
from titles. There are two other ways to set one, both in [Documents](#documents).

**Lists are documents only too.** A list is a *block* — one container that wraps
its items, not a style on each line. Type `[] ` to start a task list (checkboxes),
or `/tasks` from the slash menu. The bubble's `Text ⌄` menu offers
all five styles (tasks, bullet, numbered, letter, roman) — it wraps the current
row into a new list when the caret is in prose, and re-styles the enclosing list
when the caret is already in one. `Tab` nests an item; `Shift+Tab` brings it
back out; `Enter` on an empty item steps out one level (`3 -> 2 -> 1 -> prose`).

**Every one of these works two ways.** With text selected it formats what you
selected. With nothing selected it *arms* the next thing you type — press
`Ctrl+Shift+H`, carry on typing, and the words come out highlighted. Pressing it
again while armed cycles to the next color, and once more turns it off. Moving
the caret cancels whatever is armed, so a change of mind costs nothing.

Two things worth knowing:

- **There are no `**` markers in your text.** Formatting is stored alongside the
  text rather than inside it, so it survives splitting and joining lines and
  never appears as clutter.
- **With nothing selected, `Ctrl+B` arms the *next* thing you type.** Type and it
  comes out bold; move the caret instead and the intent is dropped.
- **…unless the caret is at the very start of a line that has text**, where it
  formats **the whole line** instead. That is what the shortcut looks like it
  should do from there, and arming an invisible intent instead looked like
  nothing had happened. Press it again to take it off. The same is true of
  italic, underline, highlight and `Ctrl+\`.

Because formatting grows rightwards, typing straight after a bold word continues
in bold. `Ctrl+B` at that point turns it back off.

### Pills

A pill is a rich element sitting inline with the text — a document or a link.
Type a trigger to insert one:

| | |
| --- | --- |
| `/` | command menu — `/document` among the rest |
| `@` | document picker, directly |
| `Ctrl+Shift+L` | a link, with a name and a URL — seeded from the selection |

**There is no `/date` any more.** A date on a block is the block's **due
date** — `/due`, below — rather than an inline pill, because two ways to put
a date on a line is one too many. Date pills written before that still show
and are still editable by clicking them; nothing was converted.

 Triggers only arm at the start of a line or after a space, so the `/` in
 `http://` and the `@` in an email do not open a picker mid-word.

 **A URL you type or paste becomes a link on its own.** Type `https://example.com`
 and a space — or press Enter — and it turns into a link pill whose caption and
 target are both the URL, no `Ctrl+Shift+L` needed; pasting one (or several) does the
 same. Only a URL with a scheme is recognised, so `file.txt`, `v1.2` and a bare
 `example.com` stay text; a trailing period or comma is left as text rather than
 swallowed into the link. `Ctrl+Z` right after brings the raw URL back. A long
 URL is shown as its host — `edgetrade-my.sharepoint.com` — so the pill never
 runs off the edge of the line; hover it (or click to edit) to see the full URL.

**`Ctrl+Shift+L` reads what you have selected.** A link is two answers — a caption and
a target — and a selection is always one of them. Select a URL and it fills the
URL in, leaving you typing the caption; select a word and it fills the caption
in, leaving you typing the URL. Either way the field you land in is the one
still to be answered, and the pill **replaces what you selected** rather than
landing beside it. With nothing selected the prompt opens empty, as before.

While a picker is open, what you type stays visible in the line and filters the
list. `Esc` dismisses it and leaves the text exactly as typed — nothing is
changed until you pick something.

**Click a document pill to follow it in this tab.** `Ctrl+click` opens it in a
new tab in the background (or reuses a tab already on that document, without
switching to it). `Shift+click` opens it in a new window.

**Links to Koru content open inside Koru.** A link to a Koru document or a
Koru chat (`koru://chat/…`) is followed like a document pill: click opens it
in this tab, `Ctrl+click` (⌘+click on a Mac) in a new tab in the background,
and `Shift+click` opens a document in a new window (a chat opens in a tab in
this window). A chat opens as a chat tab of the profile you are in; a chat
that belongs to another profile opens in a window of that profile.

**Alt+click a reference to choose where it opens** (Option+click on a Mac) —
an `@` mention, a document pill or a Koru link. A small cross appears where you
clicked: an arrow opens it in a new pane above, to the right, below or to the
left of the current one, and the middle opens it in a new tab without
splitting. Hovering an arrow shows where the new pane will go. With the
keyboard, the arrow keys move and `Enter` opens; `Esc` or a click elsewhere
closes it without opening anything. The same cross appears when you Alt+click
a document or chat in the Explore column, a queue or list on the tasks rail,
or a task on the Tasks tab; there an arrow splits the pane you are working in.

**Click a link pill to open it in your browser.** `Ctrl+click` opens the URL
without leaving Koru. Hovering a link shows where it goes, with copy and edit
buttons on the chip — copy puts the URL on the clipboard, edit reopens the
picker that made it. The pill itself shows it can be pressed — it lights
up under the pointer — while over the lines themselves the pointer is an
I-beam, so what you are about to click is never a guess.

**Click a date pill to change it** — the only way one is made now, since
`/date` is gone.

A link's icon says what kind of link it is before you open it: a link for a
secure `https` page (a broken link for plain `http`), an envelope for
`mailto:`, a key for `sftp`/`ssh`, a phone for `tel:`, and so on.

A pill is a word of its own, so making one leaves a space after it and puts the
caret past the gap. Carry straight on typing, or press `/` again — which needs
that gap to be there, since a `/` in the middle of a word is just a slash.

**An arrow key stops on a pill rather than skipping past it.** The first press
puts a ring round it; a second press in the same direction carries on. Nothing
has to be pressed to leave — any other key lets go of it. Typing while a pill is
ringed does nothing, since a pill is a thing rather than a run of letters to
overtype; backspace still deletes it.

With a pill ringed, **`Enter` opens it**:

| | |
| --- | --- |
| `Enter` | **in this tab** — it follows the link in place, the way a browser does |
| `Ctrl+Enter` | in a background tab (reuse if already open), the same as `Ctrl+click` |
| `Shift+Enter` | in a new window |

If the document is already open in another tab, `Enter` takes you to that tab
rather than leaving you with two of it. On a pinned tab, `Enter` never
replaces the pin: it focuses the existing tab or opens a new unpinned one.

A date or link pill has only one thing to do, so `Enter` reopens the box
that made it whichever modifier you hold.

`Shift+Arrow` is unaffected — it is still selecting text, and runs straight
across a pill the way it always did. A pill is one **word**, so
`Ctrl+Backspace` beside one takes the pill and stops there rather than running
on through the words behind it, and one plain backspace deletes the whole thing.

Undo puts the caret back where it was before the delete, so `Ctrl+Backspace`
and `Ctrl+Z` are a round trip. A run of deletes is one `Ctrl+Z` and the caret
returns to where the run started; undoing a deleted *selection* puts it where
the selection began.

### A chat about a paragraph

Type `/chat` in a paragraph or a list item and choose **Chat**: a new Koru AI
chat opens in a tab in front, with the page attached and the paragraph quoted
in the message box, ready for your question. The typed command is removed and
nothing else on the page changes yet. `Alt+←` (`⌘[` on a Mac) takes you back
to the page.

**When you send the first message, the paragraph gets a link to the chat**: a
sparkle and the first words of what you asked. Those words are stored in the
page, so anyone who can read the page can read them; the rest of the
conversation stays in the chat. If you send only the page and the passage,
the link says *Chat*. Close the tab without sending, or switch it to another
chat, and the page is left exactly as it was.

`@` does the same from the picker. **New chat** is its first row — with
nothing typed, `Enter` still picks the first Bot or page under it, and typing
`@chat` lands on it. Type a chat's name and your chats are listed too, so you
can link one that already exists. Private chats are not offered.

On a device that has the chat, the link shows the chat's current title and
follows a rename. Click it to open the chat in this tab, `Ctrl+click` for a
tab in the background, `Alt+click` to choose where — the same as a document
pill, and `Enter` opens it when it is ringed. With Koru AI off it says *Turn
on Koru AI to open this chat.* A chat stays on the device it was made on: on
another device the link keeps the words it was written with, is dimmed once
Koru has checked, and says *This chat is on another device.* when you click
it.

Exported to Markdown, the link becomes an ordinary link to the chat.

`/chat` is offered while Koru AI is on, in a paragraph or list item that
already exists — not in a page's title, and not from the `+` in the margin.

### Links to a Bot, a project and a terminal

The same `@` picker links a paragraph to the other things you work with
beside the page. Type `@` and part of a name:

- **A project** (with Koru Projects on). Its link shows a folder and the
  project's name. Click it and the sidebar turns to Projects with the
  project's page in front — its main worktree, or the **New session** view
  for a folder Git does not manage. Following a link never starts an agent,
  even when the worktree has a task waiting.
- **A terminal** that is running now: a shell, or an agent's terminal while
  Agents is on. A terminal that belongs to a Run, or that is a chat's own
  process, is not offered. Click the link to go to that terminal's tab. When
  the session ends — and after Koru restarts, which ends every session — the
  link reads *Session ended*, dimmed, and says *This terminal session has
  ended.* when clicked.
- **A Bot.** The `@` list shows each Bot's avatar beside its name.
  Highlight the Bot and type `#` — after typing part of its name,
  or after arrowing to it — to list its conversations. The first row is
  **Link to** and the Bot's name: `Enter` on it links the Bot itself, with
  its face, and hands over no work. The rows under it are its conversations,
  as before. Click the link to open the Bot's tab. A Bot that was archived or
  deleted keeps its name and is dimmed, and says *This Bot is not available.*

Projects, terminals and chats stay out of the list until what you type
matches one, so `@` and `Enter` still picks the first Bot or page. A bare
`@#` still lists this page's own headings.

Each link stores a name beside what it points at, and that name is what
another device, an older Koru and the phones show. On this device the link
follows a rename. Projects and terminal sessions belong to the device they
are on: elsewhere a project link says *This project is on another device.*
With the feature switched off the link stays and says which switch opens it
(*Turn on Koru Projects to open this project.*, *Turn on Agents to open this
Bot.*, *Turn on Agents to open this terminal session.*).

Exported to Markdown, a Bot link becomes an ordinary link to the Bot
(`koru://bot/…`), which opens the Bot's tab when followed in Koru; a project
and a terminal export as their names.

### The picker boxes

The `Ctrl+Shift+L` link boxes are proper text inputs, and
handle text the way a task does — everything except formatting and pills, which
a name and a URL have no use for:

| | |
| --- | --- |
| `Ctrl+←` / `Ctrl+→` | move by word |
| `Ctrl+Shift+←` / `→` | select by word |
| `Shift+Home` / `Shift+End` | select to either end |
| `Ctrl+Backspace` / `Ctrl+Delete` | delete by word |
| `Ctrl+A` | select all |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | copy, cut, paste |
| `Ctrl+Z` / `Ctrl+Shift+Z` | undo, redo |
| click | put the caret there |
| drag | select |
| double-click | select the word |

**Each box has its own undo**, and a burst of typing is one `Ctrl+Z` rather than
one per letter. It never reaches past the box: undoing in a prompt cannot
disturb the task behind it, and it stops at whatever the prompt opened with —
the URL a pill already had is not something `Ctrl+Z` should be able to erase.

A long link scrolls sideways inside its box rather than spilling out of it, so
you can work along the whole of it.

Pills are not decoration — a document pill *is* the reference, and a person
pill *is* the assignee. That is what will let the calendar and the board show
your work without you filing it anywhere twice. A **due date** is now an
attribute rather than a pill; see below.

## Tags, colors, due dates and priority

Any block — a paragraph, a list item, a whole document — can carry **tags**,
an **accent color**, a **due date** and a **priority**. They are attributes
of the block, not text in it: each shows as a small chip after the line (the
color as a dot), and clearing the attribute takes the chip away. Nothing
appears on a block that has none set.

**A chip is the control for its attribute.** Click one and the picker for that
attribute opens, over that block — the same panel the command below opens,
already showing what the block carries. The chip lights up under the pointer
to tell you. Clicking a chip does not move your caret or start a selection
in the line underneath, so you can change a due date without losing your place.
Chips on a document's **name** are clickable in exactly the same way.

**Taking an attribute off is the small `×` on its chip.** Hover any chip and an
`×` appears at its right end — on the colour dot it appears just to the right of
the dot. Clicking it removes that one thing from that one block, and one
`Ctrl+Z` puts it back: a tag chip's `×` takes off *that* tag and leaves the
others, and the due, priority and colour chips clear what they show. The chip
does not change width when the `×` appears, so nothing shuffles under your
pointer, and clicking the label (or the dot) still opens the picker. The
**Clear** row in each picker still works too — it is the same thing said with
the keyboard.

**One chip has no `×`: a task's due chip while it shows a dash.** There is no
date on it to take away, and the whole chip is the date picker instead — click
anywhere on it, including its right end. Clearing a date you *had* set works
the way it always did, and leaves the line a task with no date: the chip goes
back to a dash rather than disappearing. Stopping tracking a line as a task
altogether is a different thing, and it asks first rather than happening on a
chip.

Several ways in, all reaching the same choosers:

- **`/remind`** opens the reminder popover for the current object. Its quick
  presets, natural-language field, expanded date/time fields, optimistic
  confirmation and object-level management are described under Reminders
  below.

- **`/tag`** opens the tag chooser: type to filter your workspace's tags,
  Enter applies the highlighted one. A tag the block already carries is shown
  with a check, and **choosing a checked row takes that tag off again** — the
  list works the way a list of checkboxes does. When what you typed names
  no existing tag, the last row offers **Create tag "…"** — the tag is
  created once, for the whole workspace, and applied.

  Typing **`#tag`** in the line is the exception: those rows carry no checks,
  and typing `#home` a second time leaves you with one `#home` rather than
  none. So does applying to **several blocks at once**, where the checks can
  only show you the first block's tags.

  **It stays open, so you can apply several in one go.** The tag you chose gets
  its check straight away, the box empties ready for the next name, and the
  chooser closes when you press `Escape` or click anywhere outside it. (The
  other three pickers each set a single value, so they close as soon as you
  choose. So does the `#` shorthand below — it is one tag, typed in the line.)
- **`#`** mid-sentence works like the `:emoji:` shortcode: type `#` after a
  space and keep typing — `#mvp` — and the chooser opens over the word,
  already filtered. Enter applies the tag and takes the typed `#mvp` back
  out. At the start of a line `#` still makes a heading, exactly as before.
  It works in a document's **name** too, where it tags the document — the
  same thing `/tag` does there. A `#` in the middle of a word is just a word
  (`C# notes` types straight through), and a `#` followed by one character
  that names no tag opens nothing.
- **`/color`** lists nine named accents with a swatch beside each; the one
  the block wears is checked, and a **Clear** row appears while one is set.
- **`/due`** opens the month grid and sets the block's due date. It is the
  only way to put a date on a block — the old `/date`, which made an inline
  date pill instead, is gone. If a due is already set the grid
  opens on it, and a **Clear** row appears under the grid. `Delete` or
  `Backspace` clears it while the phrase box is empty, and **`Alt+C`** clears it
  at any time — which is the underline under the row's `C`, and the only way to
  reach Clear once you have started typing a phrase (the box takes `Delete` and
  `Backspace` for the caret then). A date-only due is a calendar date —
  the same day for every collaborator in every timezone.

  **Above the grid is a box you can type a phrase into** — `friday`,
  `friday 17:30`, `5pm`, `+4h`, `aug 31 at 9:15pm`. It takes
  everything the typed `/due` argument takes; the grammar is tabulated below.
  A grid can
  only name a day, so the box is how you say a *time* or a *relative* offset
  without going back to the command menu.

  **Enter moves the calendar rather than closing the picker.** Type `2w` and
  press Enter and the highlighted day jumps two weeks out — the box empties,
  the panel stays open, and nothing is set yet. Type `+3d` and Enter and it
  moves three days further; `-1w` takes it back a week. The `+` and `-` count
  from **the day you are looking at**, so the box is a small calculator for
  aiming the grid. **Press Enter again on the empty box to commit** the day you
  landed on — or click it, which commits too. (Two exceptions, both because a
  month grid has no cell for a clock: a phrase with a *time* in it — `5pm`,
  `friday 17:30`, `+4h` — commits straight away and closes, and a phrase Koru
  does not know does nothing at all: nothing set, nothing cleared, your text
  still in the box and the grid still there to click.)

  While the box is empty the arrow keys move the grid
  a day at a time as they always did; once you have typed something, ← and →
  move the caret in the box instead. ↑/↓ (a week) and `PgUp`/`PgDn` (a month)
  are always the grid's.
- **`/priority`** lists the four fixed levels — Urgent, High, Medium, Low —
  most important first, with the current one checked and a **Clear** row
  while one is set. Unset is the normal state; there is no fifth level.
- **`/task`** starts tracking the line as a task, and there is nothing left to
  choose — it applies the moment you pick it. Nothing about the line moves:
  the same block, in the same place, with the same words. What appears is the
  **due chip**, showing a dash while the task has no date; setting one later,
  through `/due` or by clicking that chip, fills it in. `/due` on a plain line
  does both halves at once, which is why there is no `/task friday` — say the
  date and the task comes with it.

  It works on **any line a task can be**: a paragraph, a checklist item, an
  image, and a document's own name (which makes the page a task — see below).
  On a quote, a code block, a table or a divider the row is still listed but
  **dim, with *Can't be a task* beside it**, because those keep no task state
  at all; picking it does nothing and leaves the explanation on screen. The
  way round it is the one worth having: put a checklist item nearby — *Review
  the quote* — and make **that** the task.
- **`/task_list`** puts the line in one of your lists. The picker shows the
  workspace's lists with their colours, the one the line is already in
  checked and a **Clear** row while it is in one; type to filter. A name no
  list has yet offers **New list "…"** — choose it and the swatches follow,
  with the first colour no list is wearing already picked; Enter makes the
  list and files the line in it. A line that is not a task becomes one on
  the way, since a list holds tasks — one Ctrl+Z takes back the membership,
  the marker and the typed command together.
- **`/completed`** finishes the task the line is — or reopens it when it is
  done — and is dimmed, *Not a task*, on a line that is not one. On a page
  whose title is the task, this is how the page is finished.

**Typed arguments** skip the picker. In the command menu's search box, a
command name (or an unambiguous prefix), a space, and a value commit
directly on Enter:

- `/due tomorrow`, `/due friday`, `/due aug 31`, `/due tomorrow 9am`,
  `/due friday 17:30`, `/due 5pm`, `/due 2w`, `/due +30m` — plain-English
  dates, times and durations, tabulated below. If what you typed does not parse, the month
  grid opens instead — Enter never silently does nothing.
- `/priority high` — or just `/pri h`; the four levels have distinct first
  letters.

### Every way to write a due date

The same grammar in both places: after `/due` in the command box, and in the
due picker's own phrase box. Case and surrounding spaces do not matter, and a
comma is ignored.

Two kinds of answer, and the difference is deliberate. A **day** is the same
day for everyone, everywhere — no clock is stored, so nobody's Tuesday becomes
somebody else's Monday. A **time** stores an exact moment, so collaborators in
different places agree on when it is. Anything you write without a clock in it
gives a day.

| What you type | You get | Meaning |
| --- | --- | --- |
| `today`, `tomorrow`, `yesterday` | day | Relative to your own clock. |
| `monday` … `sunday` | day | Always the **next** one. `friday` typed on a Friday means next Friday, never today. |
| `mon`, `tue`, `tues`, `wed`, `thu`, `thur`, `thurs`, `fri`, `sat`, `sun` | day | The same, abbreviated. |
| `aug 31`, `august 31` | day | This year's, unless that day has passed — then next year's. |
| `31 aug`, `31 august` | day | Same, the other way round. |
| `sept 10`, `septem 10` | day | Any first three letters or more of a month name work, so `sep`, `sept` and `september` are all September. |
| `10/28`, `28/10` | day | Slash dates. Koru reads `10/28` as October 28; if only one of the two numbers can be a month it wins whichever way round you wrote it, so `28/10` is October 28 as well. |
| `10/28/2027`, `28/10/2027` | day | Month-first and day-first numeric dates put a four-digit year last. A two-digit year such as `10/28/27` is refused because `27` is also a day. |
| `aug 31 2027`, `aug 31, 2027` | day | An explicit year is taken as written, past or future. A date that does not exist (`feb 29 2027`) is refused. |
| any of the above + `9am`, `9:30pm` | time | Twelve-hour, with `am`/`pm`. `12am` is midnight and `12pm` is noon. |
| any of the above + `17:30` | time | Twenty-four hour needs the colon. A bare `9` is refused as ambiguous. |
| any of the above + `at 5pm` | time | An optional `at` before the time reads more naturally and changes nothing. |
| `5pm`, `9am`, `9:15pm`, `17:30` | time | A time **on its own** is today at that hour — or **tomorrow** at it, if it has already gone by. Typed at 10:15, `5pm` is this afternoon and `9am` is tomorrow morning. |
| `5 pm`, `9 am`, `friday 5 pm`, `aug 31 at 9 pm` | time | A space before `am`/`pm` is fine, and means exactly what the glued spelling means — anywhere a time may appear. |
| `30m`, `in 30m` | time | Minutes from now. `min`, `mins`, `minute`, `minutes` all work. |
| `4h`, `in 4h` | time | Hours from now. `hr`, `hrs`, `hour`, `hours` too. |
| `3d`, `in 3d` | day | Three days from now names a *day*, not this time of day three days on. `day`/`days` too. |
| `2w`, `in 2w` | day | Weeks. `wk`, `wks`, `week`, `weeks` too — and `2 weeks` with a space. |
| `2mo`, `in 2mo` | day | Months, keeping the day of the month where it exists: 31 January plus one month is 28 February. `mos`, `month`, `months` too. |
| `+2w`, `+3d`, `+4h` | as above | The same units, counted from **the day highlighted in the picker** instead of from now. |
| `-1w`, `-3d` | as above | And backwards, which has no other spelling. |

A duration with no sign, and the same one written with `in`, mean exactly the
same thing: counted from now.

The `/due` command currently uses the month-first numeric order above. Reminder
entry follows the device locale instead: year-first locales accept a complete
leading year as `2027-10-28` or `2027/10/28`. A year-first locale does not
reinterpret an ambiguous yearless pair such as `10/11` as US month/day; enter
the year or choose the date explicitly.

**`+` changed meaning, and this is a change rather than a new feature.** Until
now `+4h` was just another way of writing `4h` — the `+` was decoration and both
meant "four hours from this moment". It no longer is. `+` and `-` count from the
day the due picker is highlighting, which is what makes the phrase box able to
nudge the calendar (`+2w`, then `-3d`) and what makes going *backwards* sayable
at all. With the picker sitting on today the two spellings still agree, so you
will only notice once you have moved the selection — and typing `/due +4h` in
the command menu, where there is no calendar, still means four hours from now.
`in` and a sign contradict each other, so `in +2w` is refused rather than
half-understood.

**`4h` is a duration and `4pm` is a time**, and they do not collide: the unit
decides. `4h` is four hours from now; `4pm` is the hour named. A bare **number**
is neither — `31` is a day of a month, not thirty-one o'clock, so it is refused
rather than guessed at. That is the whole rule for a time standing on its own:
it needs an `am`/`pm` or a colon (`17:30`) before Koru will read it as a clock.
Writing the `am`/`pm` a space away does not change that, in either direction:
`5 pm` is five in the afternoon, and `5` on its own is still nothing.

What is **not** grammar (yet): `next friday`, `last tuesday`, `end of month`,
`eod`, ISO dates (`2026-08-31`), and a trailing period on an abbreviation
(`sept.`). Anything unrecognised is refused
rather than guessed at, so a due date is never something you did not say. The
words are English only for now.

`/attr` is the front door to all of it: it lists the attributes a block can
take (Tags, Color, Due and Priority) and opens the same choosers.
Right-clicking works too — the document's context menu has **Complete**,
**Tags…**, **Color…**, **Due…** and **Priority…** rows beside
*Move to document…*, and
they act on the whole block selection at once: set a due on five selected
rows and one `Ctrl+Z` takes all five back. In the sidebar, a document's `…`
menu carries an **Attributes** submenu that does the same for the page
itself — and so does putting the caret in the document's **name** and typing
one of the commands, which is the same attribute on the same thing by a
different door.

**One selection it will not act on.** A document's name and its body are two
different things to put an attribute on — the page, or these lines — so a
selection covering *both* has no single answer, and the four rows are dimmed
rather than guessing: they read **Title or body, not both**. Select the name on
its own, or the lines on their own, and they come back. (This is what the menu
used to do silently and wrongly: it applied to the lines and skipped the page.)

### Finishing a task

**A task with nothing under it is its checkbox.** Tick the box and the task is
done; untick it and it is open again. There is nothing else to learn, and the
two never disagree.

**A task with work under it is different.** Its checkbox is only a checkbox —
ticking it marks that line and says nothing about the steps beneath. Finishing
the whole thing is **Complete**, in the right-click menu: it ticks the box,
ticks every checkable line inside, and finishes any tasks nested below, all as
one change that one `Ctrl+Z` takes back. The same row reads **Reopen** on a task
that is already done, and reopening only reopens the task you asked about —
nothing below it is unticked. On a line that is not a task at all the row is
there and dimmed, so the menu keeps its shape.

Putting unfinished work back under a finished task **reopens it**, on the spot.
It does not matter how the work got there. Dragging a step in, indenting one
with `Tab`, pasting one — and **typing a new one**: press `Enter` at the end of
a finished task's last step and the new, unticked step reopens the task, because
there is now something in it that is not done. So does making a line inside it
into a task of its own, with `/task` or by giving it a date. That reopen is its
own `Ctrl+Z`: one undo finishes the task again and leaves your new line alone.

**The small orange triangle** ⚠ after a finished task means it is still holding
something unfinished — hover it and it says *Has unfinished items*. You get it
when two devices disagreed while one of them was offline: one finished the task,
the other added a step to it, and both are true. Nothing is rewritten behind
your back and no work is lost; the triangle is there so you can see it happened.
Tick the outstanding step off, or press **Reopen** and finish it properly, and
the triangle goes.

### Taking a row out of Tasks

Sometimes a line stops being something to do without ever being done. **Remove
from Tasks** is the last row of the right-click menu — red, under a hairline —
and it stops Koru tracking that line: it comes out of every task view, and its
**due date is cleared**.

Because the due date is the part that disappears without leaving a mark on the
page, Koru asks first, and the question names it: *"Cut the filter menu down to
a single control" is due Aug 30. Removing it clears the due date on the row in
More Documents; the row itself stays.* A task with no date is asked about
without that sentence — there is nothing to lose.

Three things it does **not** do. It does not delete the line: the text, and
everything under it, stays exactly where it was. It does not untick the
checkbox — check state is yours, not Koru's. And it does not clear the
priority, which is an ordinary attribute any block can carry. One `Ctrl+Z`
puts the task back with its due date, in one step.

**Enter means Cancel**, here as in every confirmation in Koru: the button that
takes something away is never the one a stray Enter presses. Reach it with the
pointer, or press Tab first.

On a line that is not a task the row is there and dimmed, the way **Complete**
above it is.

The due chip keeps its text short: **Today**, a weekday name for the coming
six days (**Thu**), then **Aug 31** — with the year only when it is not this
year's — and a 24-hour time appended for an exact moment (**Thu 17:30**), or a
**dash** on a task you have not given a date. It is the same chip throughout —
which is how you tell a task at a glance, because a task is the only thing
that wears one with nothing in it.
The priority chip is the level's name. Both are quiet neutral chips: an
overdue block is not tinted red, and a priority has no color of its own —
what a date *means* today is for views to say, later.

Tags belong to the **workspace**, not to a block or a document: the chip
shows the tag's current name, so renaming a tag renames it everywhere at
once, and two people applying the same tag are applying the same thing.
A tag can carry its own accent color, which is what tints its chip.

**Case and accents do not make a second tag.** `#HOME` typed where `#home`
exists is `#home` — and it stays spelled the way you first typed it, so a
shouted version of a tag never appears beside the quiet one. This works in
every language Koru ships, not just in ASCII: `#Café`, `#café` and `#cafe` are
all one tag, so are `#résumé` and `#resume`, so are `#STRASSE` and `#straße`,
and so are Turkish `#İş` and `#iş`. It is the same rule search uses when it
decides two spellings are the same word, so a tag can never split a search
result. The flip side is that you cannot keep `#resume` and `#résumé` as two
different tags — if you need the distinction, put it in a word rather than in
an accent. If two people each make `#home` while offline, the two records fold
into one the moment they meet, and both sides agree which one survived.

**Tags nest with `/`.** `#fun/home` and `#fun/outside` are two tags under
one branch, and `#fun` is a real tag of its own — typing `#fun/home` when
there is no `#fun` yet creates both, so you can colour the branch, rename it,
or put it on a block by itself. Renaming `#fun` to `#leisure` carries the
whole branch with it and touches none of your writing.

The chooser is aware of the shape: typing `fun` lists the branch and its
children, `fun/h` narrows to the children whose name starts with *h*, and
typing just `home` finds `#fun/home` without your having to remember where it
was filed. Each row shows the branch quietly ahead of the tag's own name.
On a block the chip shows only the **last** part — `#fun/home` reads `home`,
because the line is already about *fun*.

A tag path goes at most five levels deep, and the *Create tag* row will not
offer a name that starts or ends with `/`. Extra spaces around a `/` are
tidied away, so `#fun / home` and `#fun/home` are the same tag.

A block's attributes travel with it — moved, indented, synced — and applying
or clearing one is a single undo step.

## Getting things done

`Ctrl+Shift+Enter` ticks the box on the line the caret is in — a task, a
checklist item, anything that draws one — and the line **stays where it is**.
The order of your list is something you arranged; ticking something off is not a
request to rearrange it, and a row that jumps away as you tick it takes the
next one with it out from under the pointer. On a line with no box it does
nothing.

`Ctrl+Enter` ticks a **task** line, and means something else everywhere else:
in a paragraph or a table it opens a paragraph below, and in a code block it
leaves the block. That is why ticking has a key of its own — on a plain
checklist item the unshifted key writes a paragraph rather than a tick, so
until now the only way to tick one was the mouse.

Ticking the box is not the same as *completing* a task. A task with work nested
under it has a box that is only a box: **Complete**, on the line's right-click
menu, ticks it and everything checkable below it in one step.

`F4` hides completed tasks entirely, and shows them again — which is the way to
get them out of sight when you want that.

### The tasks rail

The third icon at the top of the explore column shows **your tasks across the
whole workspace**, wherever you wrote them: a task is still a row in a document,
and this is the index of them.

Five queues, each with the number of open tasks beside it:

| | |
| --- | --- |
| **Today** | due today, or already past. Its count reads `5 · 3 overdue` when some of it is late — the only urgent thing in the column |
| **Next** | due within the week, plus anything you marked High or Urgent with no date at all |
| **Upcoming** | further out than that |
| **Later** | everything else, including work with no date |
| **Completed** | below the hairline, dimmed. An archive, not a place you work |

Under **Upcoming** sits **Reminders**, with the bell's icon and its attention
count. It is a page, like the queues: pressing it points the Tasks tab at the
full *All Reminders* page and moves the selection highlight onto the row,
Ctrl+click opens the page in a new tab behind the one you are reading, and
right-click offers the queue's one-row menu, *Open in new tab*. The compact
popover from the caption bell stays as it was — same view, two hosts.

The numbers arrive shortly after you open the rail and refresh themselves while
it is showing; there is simply no number beside a queue until the first answer
comes back, rather than a `0` that would mean *we have not looked yet*.

**Lists are your own buckets.** They sit under the queues, each with a colour
square and the same count — and `1 overdue`, in the same warm colour, when
something in it is late. A task can be in Today *and* in Bike Project: a list is
one more thing that is true about a task, not a second place to keep it.

**`+ New list` makes one where it lives**: press it, or the `+` beside the Lists
heading, and one field opens in the column with a colour already chosen from the
set the rest of Koru uses. Type a name and press `Enter`. `Esc` closes it and
makes nothing; a name another list already has is refused where you typed it,
with the field still open. There is no dialog and no settings page — a list is a
name and a colour, and that is the whole of it.

**Right-click a list to change it.** Three things, because those are the three
things a list has:

| | |
| --- | --- |
| **Rename…** | opens the same field, over the row the list is already on, with the name selected. `Enter` keeps it, `Esc` leaves it alone |
| **Color** | the same nine colours the rest of Koru uses, by name. The square on the row changes, and so does the list's chip on every task in it |
| **Delete list…** | asks first, and says why: the list goes, and the tasks in it do not |

**Deleting a list never deletes a task.** The list leaves the column and every
task that was in it simply stops being in it — the row, its words, its due date
and everything else about it are untouched, and it carries on showing in
whichever queue its date puts it — with no list beside it, because there is no
longer a list for it to be in. `Enter` in that question means *Cancel*, as it
does in every question Koru asks before removing something: the answer that
deletes has to be chosen.

### The Tasks tab

Choosing a queue or a list opens **one Tasks tab** on it, and marks it in the
column. Choosing another queue points that same tab at it rather than opening a
second — the column has one selection, and two tabs would be two answers to the
same question. The tab survives a restart, on the queue you left it on.
**Alt+click a queue or list** to choose where instead: an arrow opens it in a
second Tasks tab in a split beside the one you are in, the middle in a new tab,
and your first Tasks tab stays where it was. **Alt+click a task row** to open
the task's own page the same way, in a split or a new tab, scrolled to the task.

The heading names the queue, with today's date beside it in **Today** and the
number of open tasks after that.

**A list is another bucket, not another screen.** Choosing one gives you this
same page: the same heading — the list's colour square, its name and its open
count — the same chips, the same rows. What changes is which tasks are on it,
and that tasks with no date are perfectly normal here, so their due chip is a
dash rather than a nudge to schedule something.

**Write above the tasks.** Between the heading and the rows there is room to
write — *Write about Bike Project…* — and anything you put there is a real
document named after the page: it is in your library like any other, opens in
its own tab, and is there again on every device. Nothing is made until you
write something. The note grows as you write, up to about forty percent of
the page, then scrolls on its own. `Esc`, or a click on a task, puts the
keyboard back on the list. If the note could not be saved to the Koru Store
the band says so and offers *Try again*; nothing you wrote is lost, it is
kept on this computer until it lands.

**The first row is where you add one.** Click *Add a task…*, type, and press
`Enter` — or, with the keyboard on the list's first task, press `↑` once more
and the caret lands in that row without you reaching for the mouse. `Esc` leaves
it again. A task with no date lands in **Later**; one typed while you are looking
at a list joins that list. If the last word or two is a date — `tomorrow`,
`friday`, `in 3 days`, `aug 31` — it is taken off the title and shown as the due
chip *before* you commit, so you can see what you are about to make. `Esc`
closes the row and makes nothing, and typing only a date word makes a task with
that name rather than an untitled one due then.

**Type `/` in the row for the rest.** `/due` opens the calendar, `/priority`
the four levels, `/task_list` your lists — the same three pickers a row's `…`
offers — and what you pick rides on the row as a chip beside the words until
you press Enter. A picked date outranks a typed one, so the word stays in the
title. The row is the same on every page: a queue, a list, Completed.

**What you just finished stays where you finished it, if you ask.** Ticking
a task takes it off the queue at once, which is the point — but sometimes you
want to see what you have done this morning without leaving the page. The
`…` at the top of any queue or list offers **Show recently completed**: turn
it on and anything finished today or yesterday is listed where its date puts
it, struck through, beside the work still to do. The number beside the queue
does not change, because it counts what is still open.

**Completed is a window, not an archive.** It lists what you finished
recently — the last month — so it stays a page you can read rather than one
that only grows. Nothing is deleted and nothing is hidden from the document:
a task that has fallen out of the window is still in its page, still ticked,
and still found by searching `/task_state completed`. To see the lot, search for
`/task_state completed`, which finds every finished task whatever its age.

Work you finished before this was built has no completion date recorded, so
it keeps showing until you reopen it, finish it again, or take it off Tasks.

**A task that lands somewhere else says so.** Type one due in three weeks
into Today and it is Upcoming's, not this page's: a toast says *Added to
Upcoming* with **View task** — the queue, with the row lit for a moment so
you see where it landed, and Back brings you here again — and **Undo**,
which takes it off Tasks. Filed in a list, the toast names the list and
*View task* opens it.

Press **Alt+3** to open the Tasks sidebar and focus its queues. Up/Down browse Today, Next, Upcoming, Later and Completed; Home/End reach the first or last queue. Enter or Space opens the focused queue, and Escape or Tab returns the keyboard to the page. From a Tasks page, **Ctrl+Shift+E** returns focus to the queues; press it again to close the sidebar. On a task in a document, that chord still reveals the task on its Tasks page. On Windows, assistive technology can also read and activate these five queues, including which one is selected. List creation and editing are separate controls and are not covered by this route.

To link an existing document or file to a Tasks page, press **+** above the
task list and choose **Add existing document or file…**. Search by title across
the workspaces in your current profile; `doc:` and `file:` narrow the results.
The link shows the item's title and opens the original. You can remove the link
without deleting the document or file.

Files attached from another workspace offer Open, Save As, and Remove attachment.
Rename, trash, and note editing are available in the file's owning workspace.
Files owned by the current workspace retain their full file menu. Removing an
attachment removes only the reference from the Tasks page, leaving the file intact.

Each row carries:

| | |
| --- | --- |
| the **circle** at its head | tick it to complete the task, wherever it lives and whatever kind of row it is |
| its **title** | with its own icon when it is an image, a file or a whole page |
| a **context line** | the document it lives in, folded in after the title — the same one line on every page. A task typed straight into this view has no page and shows nothing here; the missing page icon before its title is the reading |
| **chips** | its due date (a dash when it has none, warm when it is late), its priority, the list it belongs to, and *In trash* when its document has been binned |

**Clicking a row selects it** and leaves you on the page — you can run down a
queue reading it without losing your place. Everything you can do to a row is
in its `…` menu, or a right-click: *View in origin*, *Complete*, *Due…*,
*Priority…*, *List…*, and *Remove from Tasks*. *View in origin* takes you to the
document the task lives in, scrolled to that line, in a tab of its own, and
`Enter` on the selected row does the same. **Double-clicking a row opens its
origin in a new tab**, which leaves this page where it is — going back does
not return you to a queue and a row, so the second tab is the way back.
**`View in Tasks`** — on a due chip's menu, or `Ctrl+Shift+E` with the caret
on a task — opens the Tasks page on the queue the task falls in with its row
selected, and opens the column on the rail beside it. It is *View in origin*'s
return leg, and the two share one chord meaning: *show me where this lives*.
**`Due…` and `Priority…` act on the page**: the calendar opens over the row —
the same month grid, phrase box and *Clear* row the document's `/due` shows,
opened on the task's own day when it has one — and the priority picker offers
the four levels with *Clear* under them while one is set. Pick, and the row's
chip changes where you are; nothing opens and nothing moves. The calendar's
phrase box takes the same words `/due` does — `friday 17:30`, `+2w`, `in 3d` —
counted from the day the panel is showing. *Remove from Tasks* asks first, and
says what it does: it clears the due date and takes the row off this list —
**the row itself stays where you wrote it.**

**A page is up to half a minute old**, so a row you press may name a task that
somebody — you, in the document, or another of your devices — has since taken
out of Tasks. Koru does not quietly open the line underneath it: it says *This
task doesn't exist or was removed*, refreshes the page so the row goes, and
leaves you where you were. The same sentence answers a date or a priority
picked for a row that stopped being a task while the picker was open — a
deadline alone would have made it a task again, and a page of tasks must not
resurrect one you removed. The line is still in its document, unharmed; it is
just not a task any more, and following a task that no longer exists to a
paragraph nobody asked for would be the wrong kind of helpful.

**What you change here changes at once.** A task you add is on the page as
you press Enter, a tick takes the row off the queue, a new date moves it, and
the numbers beside the queues move with it. The store confirms a moment
later; the page and the rail keep asking it until its answer includes what
you did, and if a change is refused — the task was removed under you — the
row comes back the way it was and the toast says why. A task typed into the
page has no origin document, and its menu offers none; one that came from a
document wears a small page icon before its title, so the two kinds tell
apart at a glance.

**A row in a list leads there.** On Today or any other queue, a task that is
in one of your lists offers *Go to list* on its menu, and clicking the list's
chip on the row does the same: the page moves to the list, with the rail's
row selected. On the list's own page the chip is just the label it always
was. The date and priority chips are labels everywhere — their changes go
through *Due…* and *Priority…*. Back returns to the queue you came from.

**Following a task lights it up.** Enter, a double click or *View in origin*
opens the task's document with its line flashed for a moment, the way a
search result is, so you can see which paragraph you were sent to.

**A task you typed here can be given a page.** Its menu offers *Create
document* in place of *View in origin*: a new page named *Notes* and the
task's words appears at the top level of the workspace, and **the page is
the task** — its title wears the due, the priority and the list the row had,
and the caret waits on the empty line under it for whatever you want to
write. The row here reads the page's name from then on, shows the page's
icon, and *View in origin* takes you to it. Back, or closing the page's tab,
returns you to the list. To finish the page, type `/completed` in its title:
the title strikes through and the task moves to Completed; `/completed`
again reopens it.

**`List…` puts the task in one of your lists**, without going anywhere: a small
chooser opens over the row with your lists in it, the one it is already in
ticked, and *Clear* at the bottom to take it out again. A task can only be in
one list at a time, so choosing another moves it. The list's name then rides on
the row as one more chip — which is how a task is in Today *and* in Bike
Project without you having to keep it in two places. If you have not made a list
yet the chooser says so, and the sidebar is where one is made.

A completed task is dimmed and struck through. One still holding unfinished work
underneath it wears a warning triangle, the same mark the document view uses.

**Upcoming groups its rows by week near and by month far**, under a quiet rule:
*This week*, *Next week*, then *Later in September* over everything falling in
that month. The rules are there while the list is in date order — sort it by
priority or by when it changed and they go, because a heading that named a week
would then appear halfway down the page again.

**And back again.** In a document, right-click a task row — or any of its
chips — for **Go to task**: it opens the Tasks page on the queue that task
falls in, with the row selected.

**The tab is named for the page it is showing** — *Today*, *Next*, or the
list's own name with its colour beside it — because one Tasks tab serves every
queue and every list in turn, and the strip is where a window you are not
looking at tells you where you were. `Ctrl+Shift+E` on that tab opens the
column on the tasks rail with the same queue or list selected.

**One tab, unless you ask for another.** Pressing a queue in the rail re-points
the Tasks tab you are on. **Ctrl+click**, or right-click → *Open in new tab*,
parks it in a second tab instead and leaves you where you are — which is how
you keep Today in front of you while you go through Later.

### Narrowing what you are looking at

Under the heading is a row of **chips**, and each one is a filter the store
applies — the list you get back is the list that matched, not a shortened copy
of the one before it.

| | |
| --- | --- |
| **Priority ≥ High** | only work marked High or Urgent |
| **Any date** | on a **list**, *when*: one chip you press through its answers — *Any date*, *Overdue*, *This week*, and back. A list covers all of time, so which stretch of it you are looking at is worth saying. A queue is already a stretch of time, so it does not offer this at all: *This week* over **Next** would be this week's work inside this week's work, and *Overdue* over a queue that starts today can never match anything |
| **Open** | on a **list**, whether you are looking at open work, completed work, or both. A queue already says which — Today is open work and Completed is the archive — so the chip is only offered where it can change something |

A chip that is on **inverts** — dark, with an `×` — and the rest stay grey; they
combine, so on a list *Priority ≥ High* and *Overdue* together is the late work
that matters. Press an inverted chip again to switch it off. A filter you set
on a list is cleared when you leave it, so nothing narrows a queue without a
chip on screen saying so.

The **`…`** at the top right holds the three things that change what comes back
rather than how it is arranged:

| | |
| --- | --- |
| **Show completed inline** | completed tasks among the open ones. On a queue this is dimmed, and says why: a queue is open work, and Completed is its own queue |
| **Show removed to trash** | tasks sitting in a document's bin, each wearing an *In trash* chip. Off unless you ask |
| **Sort** | *Due date*, *Priority* or *Modified* |

**The menu stays open** while you change these, so you can see a check move and
change a second one without opening it again. `Esc` closes it, and so does a
click anywhere else.

An **Updating…** chip appears beside the `…` when one of your workspaces is
still catching up on its index. Nothing is hidden while it is there: the rows
you are reading are real, and the chip only says another few may still arrive.

### When a queue is empty

An empty page says one line, on the row where the first task would be — never a
picture in the middle of the screen.

| | |
| --- | --- |
| **Nothing due today.** | this queue is empty. **Add a task** sits at the end of the line and puts the caret in the row above it |
| **Nothing in this list yet.** | the same thing on a list |
| **Nothing completed yet.** | the archive, which offers nothing to add — a completed task arrives here by being completed |
| **· Checking your workspaces…** | one of your workspaces has not finished being read yet. It is worded away from the others on purpose: a zero mid-sweep is not the same as having nothing |

If the store could not be reached, the line says so instead — that one you can
act on, and the others would be a guess.

### The keyboard on this page

`↑` and `↓` move down the rows; from nothing, `↓` takes the first and `↑` the
last. `Enter` goes to the selected row's origin, which is what the menu's first
row does. The **menu key** (or `Shift+F10`) opens that row's `…` menu where the
button is.
`Esc` lets the selection go. Clicking a row moves the selection to it, so what
you press next acts on the row you just touched.

While you are typing in the capture row it keeps the keyboard: `Enter` commits
and `Esc` closes it.

## Reminders

Reminder preferences belong to the current Profile. Linked devices exchange
them directly when both peers are available, even without Koru Cloud. An open
Settings → Reminders screen refreshes when another device changes those
preferences.

**End of day time** accepts a local `HH:MM` time; leave it empty or use **Clear
time** to keep the profile default unset. **First day of week** controls what a
reminder phrase such as `next week` means: **System default** follows this
device's regional calendar, while **Monday** and **Sunday** are explicit
profile-synchronized overrides. `next week` resolves to 9:00 AM on the first
day of the following week. **Default tone** is a dropdown of the operating-system
sound and ten Koru tones; the play button beside it plays the chosen tone
once (Windows). **System default** for the first day of the week names the day
it means on this computer, and **End of day time** is a 24-hour time such as
`17:30`. These profile defaults synchronize with the profile.

**Deliver on this device** controls only the computer where you change it.
Switching it off withdraws this device's pending native notifications without
deleting reminder rules; switching it on repairs the native schedule from the
synchronized rules. Going offline, losing permission, or losing the Agent does
not change the switch you chose. Other computers and phones are not controlled
from this row.

The notification row shows the operating system authorization reading. Only
the explicit **Allow notifications** action may show a permission prompt;
refresh, repair, scheduling, and **Test notification** never prompt. The test
uses real native delivery and creates no reminder. If notification settings or
the native schedule need attention, Settings offers the direct system-settings
or repair action.

**Reminder health** is a factual panel, not a score. It reports whether this
device is enabled, the next scheduled reminder, the last successful scheduling
synchronization, and one actionable failure without examining reminder text.
When the first reminder needs Koru to start at sign-in, Settings asks once and
records either answer; declining leaves the reminder active. Mobile reminder
delivery remains phase 2.

Type `/remind` on a task, document, or other object, or choose **Add reminder**
from its context menu to open the reminder popover. You can enter a natural-language time, choose **Later today**
(at 6:00 PM, before that time), **Tomorrow** at 9:00 AM, or **Custom**, or open
**More options** for explicit date and time fields. Nothing is saved until you
choose **Set reminder**. Escape or a press
outside cancels the unsubmitted popover.
Partial or invalid date/time values keep **Set reminder** unavailable. A past
time is never silently accepted: Koru shows a proposed future time for explicit
confirmation. If **end of day** has not been configured, Koru asks you to set
it. Select that request to open Settings → Reminders with **End of day time**
focused and scrolled into view. Ambiguous timezone abbreviations are not
guessed. Numeric dates use the
current locale's order, punctuation, and digits, and the clock follows the
operating system's 12/24-hour preference. Compact reminder confirmations,
chips, and list rows show time in the current device zone; a reminder created
with an explicit zone labels that display zone, and its confirmation also names
the canonical authored zone when they differ. The authored zone name appears
below its structured fields, which show and resolve that zone's wall time even
after the device changes zones. Canadian English and French dates use
year-month-day; other supported regional formats likewise keep their local
order and punctuation. In those Canadian locales, `/remind 2027-10-28` is a
valid complete numeric date; an ambiguous yearless pair is not guessed as a
US month/day date.

At/before-due reminders keep their
relative meaning and are edited through the natural-language field in phase
one; the shown date/time is only a preview.
Minute- and hour-relative phrases such as `in 1 min` land on the minute shown by
the interface: seconds are zeroed at the reminder boundary. `/due` retains its
exact elapsed-time behavior.

Tab and arrow keys move focus through visible controls. Enter or Space activates
the focused control; typing changes the natural-language phrase only while that
field is focused.

**Ctrl+Shift+R** opens the reminders on the item your cursor is in: the one
already saved, so you can read, change or delete it, or a new one when there is
none. It is the keyboard equivalent of selecting the item's reminder pill, and
it always shows what storage came back with — not what you typed, and not the
pill that appeared while the save was still going.

Submission removes only that command's exact text and immediately shows its
inline reminder pill, which remains visible while saving completes. Several
reminders may save independently. A failed save shows recovery controls for
**Retry**, **Edit**, and **Dismiss**; dismissing them does not restore command text.

That recovery pill floats near the top-right and belongs to no panel, so
**`F6`** is how you reach it without a mouse: `F6` moves focus into the window's
chrome, and a standing recovery pill is the first thing it lands on. `Tab` and
the arrows move across **Retry**, **Edit** and **Dismiss** — across every pill,
if more than one save failed — `Enter` or `Space` chooses one, and `Esc` leaves
the pill without recovering anything, which puts you back where you were typing.
Pressing `F6` again moves on to the caption bell, its other stop; with nothing
failed, `F6` goes straight there as it always did.

An object shows one inline bell pill per reminder occurrence, immediately after its
text and other metadata pills. Several reminders remain separate rather than
collapsing to a count. A paused reminder shows a pause icon instead of a bell.
A snoozed reminder shows a bell-with-`z` icon and the absolute date and time at
which that occurrence will be delivered again, rather than its original time.
A handled occurrence remains visible with its schedule struck through.
On a task, a small red dot on the checkbox means one of its reminders has
fired on this device and is still unhandled. Upcoming, snoozed, paused, and
handled reminders do not show that attention dot.
When a full pill does not fit inside the document, it moves intact to the next
line; its schedule is not cut off. Right-aligned text keeps reminder lines at
the document's right edge. Select a pill to edit that exact reminder. Add another
from the object's **Add reminder** context-menu action. Right-click a live
reminder pill for that reminder's **Edit**, **Pause** or **Resume**, and
**Delete** actions. A handled pill offers only **Edit** and **Delete** because
there is no live occurrence left to pause. The document formatting toolbar stays closed. Saving an edit closes
the reminder editor. Pause, resume, delete, handled history, and history
clearing also remain available in **All Reminders**.
If loading or an update fails, reminder changes are disabled and offer
**Retry** or **Discard**.

The caption bell shows reminders delivered on this device that still need
attention; counts above 99 display as **99+**. Open it to find **All Reminders**
first, the next future delivery (including a snoozed occurrence when it is
earliest), then recent fired-but-unhandled reminders
with Open, Snooze, and Handled actions. Its height never exceeds 400 pixels.
Handling one row removes it in place and decrements the badge; the popover and
the other fired rows remain where they are.
Choose All Reminders for the profile-wide view inside the same bell popover; use the
left-arrow control beside All Reminders to return to reminder attention without
closing the popover. The filters are content-sized chips that flow to another
line when necessary. Snooze offers minus and plus controls for 1, 5, 10, 15, and 30 minutes
and 1 hour. Its preview shows the accumulated duration and final date/time; the
chosen instant is fixed when you confirm. The view filters All,
Needs attention, Coming up, Snoozed, Paused, and History; All leaves handled
history out. Rows open their exact source and offer the actions valid for their
state. Pause and Resume follow the reminder rule itself, including when an
unavailable source makes an enabled reminder appear effectively Paused. Clear
all history appears only in History and requires confirmation.
The Reminders row in the Tasks sidebar opens the same view as a full page in
the Tasks tab; the Agent tray and a missed-reminder summary open the bell's
compact presentation of it.

On a Windows notification, **Snooze** opens Koru at that exact reminder and
shows the same duration chooser; nothing is snoozed until you confirm a time.
**Handled** immediately handles only that occurrence, withdraws its native and
bell attention, keeps it in History, and leaves its inline schedule struck
through. **Open** and dismissing the Windows notification do not handle it.
If Agent restarts while Koru remains open, the window reconnects and registers
its current profile and workspace again. The bell then refreshes from Agent's
current reminder snapshot, and later Windows actions continue to open their
exact source rather than falling back to a generic Koru launch.

## When undo says no

`Ctrl+Z` reverses your own work, and only your own. If a change has arrived from
another window or another peer since, the underlying store will sometimes refuse
rather than risk unpicking somebody else's edit — and the status bar says so
instead of leaving you pressing a key that does nothing. Carry on; the message
clears itself the moment you do anything else.

Your work is written out when you pause for a moment, and at least every few
seconds while you are typing without one. Closing the window writes it too.

## Appearance

Choose the theme under **Settings → Appearance**:

| | |
| --- | --- |
| **System** (default) | Match Windows; follow live when Personalisation changes |
| **Light** / **Dark** | Sticky; ignore OS theme changes until you pick System again |

The status bar does not show the theme. There is no keyboard shortcut for it.

**Caret color** is four swatches below Text rendering on the same page (default
neutral, blue, amber, violet). Each is tuned for light and dark, and the text
**selection** tint follows that colour. **Caret width** is the row under them:
Thin, Med, Thick, 4×, 8×. **Caret height** is the next row: Short, Med, Tall
(Med is the default letter-height scale). In italic text the caret slants with
the letters. All of these are yours only — documents never store them.

| | |
| --- | --- |
| `F7` | documents only — cycle the page layout: Page → Narrow → Full |
| `Ctrl+Shift+P` / `N` / `G` | documents only — Page, Narrow or Full width outright |
| `Ctrl+Alt+A` | pin the window above other windows (per-window; the title-bar menu toggles it too) |
| `Ctrl+=` / `Ctrl+-` | zoom in / out (or `Ctrl` + scroll); `Ctrl+0` resets |

## The title bar menu

On Windows and Linux the Koru logo sits at the top left above the app rail
(macOS keeps native traffic lights there). The sidebar toggle and Search sit
beside each other — right-aligned before the tabs when the explorer is open,
and folded beside the logo when collapsed — separated from the tabs by a short
vertical divider aligned with the pane edge. Collapsing hides both the explorer
and the app rail so the document fills the window. While collapsed, pressing
Alt+number (or Alt+H for Home) slides that app's explorer in from the left as a
floating panel without resizing the document; picking an item, clicking outside,
or pressing Escape slides it back out. While collapsed, an Alt+number preview
also waits two seconds if the pointer stays outside (keyboard activity restarts
the timer). Use the sidebar toggle to dock the rail and explorer again.

The top-right keeps direct **minimize**, **maximize/restore**, and **close**
controls. The leftmost control is an overflow `…` menu. Move the pointer onto it
or click it to open application destinations:

| | |
| --- | --- |
| Always on top | Switch, or `Ctrl+Alt+A` |
| Theme | System, Light or Dark |
| Zoom | Minus, current percentage and plus; Reset appears away from 100% |
| All settings | `Ctrl+,` |

The switch shows whether this window is pinned. Theme, zoom and the switch
update immediately while the menu stays open. Internal builds show the branch
and a `dev` label in a separate footer. Feedback is in the profile menu's
**Help and feedback** submenu.
Opening the menu never changes the overflow glyph into a close button; clicking
it again dismisses the menu. Walk straight down into the panel to reach a row,
or press `Esc` to close it.

**Double-click the empty part of the title bar** — anywhere past the tabs — to
maximise, and again to bring it back. Dragging that same strip moves the window;
a maximised window has to be restored first, which is what the double-click is
for.

`Ctrl` while clicking the direct close control hides Koru behind the Koru Agent
icon instead of quitting it. The plain close control still closes the window.

A standalone document window puts the document's **name in its title bar**
rather than as the first line of the page. `F2` renames it from there — it works
even with the window menu open, since that menu is about the window and this is
about the document in it.

Nothing is lost by closing a window: your work is written continuously, and the
window comes back with its tabs.

**The Settings tab** (`Ctrl+,`) is a list of pages down its left —
**Account** (Cloud, Devices, Profiles and Workspaces), **Preferences** (Appearance, Editor,
Reminders, Terminal, System and Shortcuts), then **Agent runtimes** under **Coding**, the
current one marked by an accent rule — with a search box above them that
narrows the list by what a page holds (type *microphone* and only Editor is
left; Enter opens it). In a narrow window or split pane the list becomes a row
of chips above the page, so the page keeps its full width. Each page groups its settings into cards
of rows: the setting's name on the left, one control on the right. A choice
among a few short words is a segmented control; a longer list — fonts,
languages, microphones, tones, the renderer — is a dropdown showing the value
in force, opened with a click or Enter and stepped with the arrow keys.

Welcome’s **turn on text recognition** and **Customize your terminal** links
open the relevant Settings section; the first also starts text recognition's
download, as **Turn on** there does. Back returns to Welcome at its previous
scroll position; Forward returns to Settings. This also works when the
Settings tab was already open.

**Settings → Shortcuts** lists the shortcut registry by context: Window,
Tabs and columns, Document, Editing, Terminal and AI chat. Chords use this
platform’s modifier labels; internal-only bindings are marked. Search a
command or chord to narrow the list. The Zoom row in App fonts also teaches
zoom in, zoom out, reset, and holding the primary modifier while scrolling.

Welcome’s **Access your Koru workspace via MCP** section retains each local
client’s registration command. Below it, the Cloud option explains that a
subscription includes Cloud MCP and 100 GB of cloud storage, shows the remote
endpoint `https://mcp.koru.do/mcp`, and links **Subscribe** to
[Koru pricing](https://koru.do/pricing).

**Icon style** is under **Settings → Appearance → Interface**. Choose
**Phosphor**, **Tabler**, **Lucide**, or **Remix** to change the app's icons immediately.
Hover a menu item or highlight it with the arrow keys to preview its icons.
Click or press Enter to keep it; dismiss the menu to restore your saved style.
Your choice is remembered when you reopen Koru. Until you choose one, Koru
uses its default style, Tabler, and follows it if a later version changes it.
Emoji, provider logos, and packaged Windows file/taskbar artwork keep their
own artwork.

**Scroll speed** is on the same page, under *Interface*, after the font sections: how far one notch
of the mouse wheel moves a page: **1×, 2×, 3×, 4×, 8× or 16×**. It starts at **2×**, twice
the step Koru used before the setting existed. A trackpad that scrolls by
pixels follows your fingers and is not changed by it.

The Settings search filters the navigation and keeps only matching preference
sections on the right. Searching for **Scroll** finds **Appearance → Interface →
Scroll speed**, also using its translated label in other languages.
Matches in labels, explanations and choice values are
highlighted in yellow. **Escape** clears the query and restores the page even
after focus has left the search field. An open dropdown closes first.

In **Editor → Documents**, **Page background** shows all available color
swatches together, including the default. Choose a swatch directly. It is
available for Page width; Narrow and Full do not have a page background.
Agent permission choices mark **Yolo (not recommended)** in red; selecting it
retains the same full-access behavior as before.

**Text rendering** is on **Settings → Appearance**, below the theme's base and
accent colors. These rows say **Base color** and **Accent color**; they show
the active theme's choices. Light and dark keep separate choices; **System** uses the set for
your operating system's current theme. The window's **…** menu also offers
**System / Light / Dark**. **Caret** comes directly after Text rendering, with
an independent color for each theme and a shared shape. Its selection tint
follows that theme's caret color. **App fonts** follows Caret,
with App font, Zoom, Chat font and Density. Its **Editor → See editor settings**
link opens **Settings → Editor**, where **Document fonts** comes first.
Document links use your chosen accent color.
**Heading weight** offers **500** or **600 (default)** for document titles and
all heading levels. A font without the requested weight uses its nearest face.
Changing this weight refreshes layout; body text and app labels keep their weights.

On Windows, DX12 (including Auto) and Vulkan share the same light mode
defaults. Both use **font hinting on**, **Area** antialiasing, **0 physical
pixels of offset on both axes**, **gamma 1.25**, and **0% faint-edge cutoff**.
In dark mode, DX12 changes only gamma to 1. Vulkan uses MSAA16, gamma 0.75
and cutoff 15%.
Hovering a dropdown option previews it immediately; clicking saves it and
dismissing the dropdown restores your saved choice. **Restore defaults** resets
only the current backend and theme. Existing explicit rendering choices are
preserved. Larger gamma values reduce faint edge coverage; cutoff removes it
below the chosen threshold, so excessive values can make small text jagged.
The offset changes where glyphs meet the screen's pixels without changing font
size, wrapping or line spacing. Antialiasing affects the whole window's sampling.
The other controls affect glyphs, preserving images and UI backgrounds.
Other desktop platforms offer the same controls but begin with hinting on,
Area antialiasing, zero offset, gamma 1 and zero cutoff. Judge changes at normal
zoom, including accented letters and both light and dark themes.

**Fonts and density** are on the **Appearance** page: a **Density** control
(Compact / Normal) and five font dropdowns — the **app** font
(tabs, sidebar, pills, panels), the **chat** font, and three document roles,
**body**, **headings** and **code**. **Compact** tightens vertical spacing and
line height across documents, terminals, chat, and controls while keeping your
configured font sizes unchanged. Each dropdown lists every family set in that
family's own face, so you see what you are choosing. On Windows, **Segoe UI**
appears directly in these lists when installed; it does not require opening
**More fonts…**. It remains an installed font, so another device without it
uses the existing missing-font fallback. While a font list is
open, the family under the pointer, or reached with the arrow keys, is shown
across the whole app at once: point down the list to compare. Only a click
or Enter keeps it; Escape, a click elsewhere or scrolling away puts your
chosen font back. **Preview in sample document**, at the right of the
*Document fonts* title, opens an editable sample page — headings, a
paragraph with bold, italic, code and a link, three kinds of list, a quote,
code block, callout, table and bundled Koru logo — beside Settings, so you
choose fonts on the left and see
them on the right as you go; the sample also follows the size and the theme.
Try typing and formatting in the sample. Its callout explains that edits reset
when you close it: it is not saved and is not in your library. Pressing the link
again brings the open sample forward. The theme is chosen from
three preview tiles at the top of the same page. A document's page menu
also has a **Typography** group whose Body / Headings / Code rows cycle a
role's family for a quick in-document switch, and its *Page settings*
heading carries a **Global settings** link that opens this tab on its
**Editor** page, where the defaults for new documents live. Twelve families span sans, serif,
rounded and mono; code defaults to JetBrains Mono.

**Base color** and **Accent color** sit directly below Theme on the
**Appearance** page. Only the active theme's swatches are shown; switching
themes reveals its saved choices. Base color tints the window's frame — the
title bar, the rails and the margins around your pages. The first swatch is
the theme's own color, followed by presets and a custom swatch. Each
theme keeps its own choice, so switching between light and dark shows the
color you picked for each. The choice is saved with your other appearance
settings and follows you to your other computers.

Select **+** at the end of either row to preview a custom color. Drag on the
color field and hue strip, or enter a six-digit hex value such as `#3B6BB5`.
If contrast is low, click **fix** beside the ratio to improve readability.
Choose **Done** or click outside to save your change. Press **Escape** to
cancel or choose **Reset to default** to restore the theme's color. The last
swatch keeps your last custom color even when you switch to a preset. Select
it and choose **Done** to use that color again. You can also
choose a custom accent from the **Customize** card on the welcome page.

The bottom of the picker shows up to seven recent custom colors, most recent
first. Base, accent, profile and workspace pickers share this row. Select a
color to preview it, or hover over it and click **×** to remove it from
the row. Removing a color leaves any place already using it unchanged.

**The chat font** is the row under the app font. It sets the face of the
messages in a chat — yours, the agent's answers, its notes between tools, a
reply as it streams — and of the box you type in; code inside a message keeps
the code font, and the chat's headers, buttons and notices stay in the app
font. Until you choose one it is **Follow app**: the chat uses whatever the
app font is, and changes with it. Pick *Follow app* again to go back. It has
no size of its own; the chat follows the app's text size.

**Any font installed on your computer** can be chosen for the app, chat, body,
headings or code: every font list ends with **More fonts…**, which opens a
searchable list of your installed fonts, each name shown in its own face.
The list scrolls by wheel or its draggable scrollbar. Search and the
**Show all fonts** footer remain separate from the scrolling rows.
Type to filter; the arrow keys preview the lit font across the app, and
Enter or a click keeps it. For **code** the list starts with monospaced
fonts — press Tab, or tick *Show all fonts*, to see every font. The first
row, *Default (…)*, goes back to Koru's default for that role. A font you
picked this way is listed, ticked, after the built-in ones. If your settings
reach a computer that does not have that font, Koru draws its default there
and the list shows *Name (not installed)*; your choice is kept for the
computers that have it. The terminal's own **More fonts…**, on a terminal
tab's font menu, uses the same list.

**Document text size** is the **Size** row in *Document fonts*:
14 to 22 px, 14 by default to match app text. Explicitly chosen sizes stay as
chosen. Every document follows it — headings, code
blocks, checkboxes and the space between blocks grow with the text, so a
page reads the same at any size — while the app's own text, the chat box and
the terminal keep theirs. Point down the list to preview a size in this
workspace's open documents; a click or Enter keeps it, and other workspaces
follow. Larger still is what zoom is for. Koru opens at your size, fonts and
theme from its first frame when its settings answer within moments of
starting; if they are slower it opens with the defaults and settles.

The five roles are separate on purpose. Setting the app font to a monospace
makes every *pill* monospaced and leaves the sentence around it alone. All five
are remembered and come back when you reopen the app.

**Zoom** (`Ctrl+=`, `Ctrl+-`, `Ctrl+0`, or `Ctrl` + scroll) scales the whole
window — text and chrome together — and rewraps the content to fit, between
50% and 200%. A percentage flashes centred as the value changes, and the level
is remembered across restarts. It is `Ctrl+=` rather than `Ctrl+Plus` because
the latter is `Ctrl+Shift+=`, which is already superscript.

**Every choice on this tab saves as you make it.** There is no Apply button and
never was one; what is new is that a second Koru window open beside this one
follows along within a moment, rather than the two disagreeing until one of them
was closed. The same is true of Koru AI's window and Koru Terminal, which take
the theme, the caret and the fonts from the same place.

The **Spelling** card on the **Editor** page controls spell checking and its
language. When the dictionary for that language is not on this computer, a
**Dictionary** row says so, with its size, and **Download** fetches it —
checked against a fixed fingerprint before it is installed — and spell
checking starts without a restart; if the download fails the row says so and
offers **Try again**. Every language recognizes “koru” (including “Koru”),
“Māori” and “Maori” by default. Words added
with **Add to dictionary** belong to the active Profile and follow it to linked
devices. **Clear personal dictionary** asks for confirmation, then removes all
of those added words from that Profile on every linked device. The language's
base spelling files remain local application resources and are never synced;
when the selected files are missing, Settings says that spell checking cannot
run on this device instead of silently presenting an enabled but inactive
checker.

**Two settings belong to this computer rather than to you**, and they sit on
the **System** page (the renderer under *Advanced*). Neither follows you to
another machine, because neither would be true there.

**Renderer** picks the graphics backend Koru draws with — **Auto**,
**DirectX 12**, **Vulkan** or **OpenGL** — and applies the next time Koru
starts, which the row says. The row shows what is recorded for that next
start: if the choice could not be saved, it stays on the old one rather
than pretending. Auto is right for almost everyone; the others are
for a machine whose driver misbehaves. Nothing can be broken by choosing wrong:
a backend that will not start is reported and Koru falls back to the one that
works.

**When the last window closes** decides what ✕ does when it is the only
window left. **Keep in background** is the default — Koru stays ready in the
notification area, so global search still answers and opening it again is
instant instead of a fresh start. **Ask** puts the question each time, and
**Quit** closes Koru outright. If the Koru Agent is not running there is no way
to bring Koru back, so ✕ closes it whatever this says; and a window closing for
an update always closes properly.

**Choose which coding agents Koru shows** on **Settings → Coding → Agent
providers**. Under **Enabled agents** is one row per agent Koru supports —
Claude, OpenCode, Grok, Kimi, Codex, GitHub Copilot, Qwen Code, Antigravity,
Muse and Devin — each with its mark, its name, a switch, a **Setup guide ↗** link to
the agent's own install page, and its status in plain words: **Ready**;
**Not installed**, naming the program that is not on your `PATH` (*`grok`
isn't on PATH.*); or **Needs attention**, with the reason Koru already knows —
a version Koru does not support yet, signed out, the program a chat runs the
agent through missing (Claude's `claude-agent-acp`, say), the agent's program
not starting, or a check that failed. A version row names the version found
and the one Koru needs: *Found 1.18.25; Koru needs 1.18.27 or newer.* Every
agent is accepted from a checked release onwards, so a newer release of the
agent works without waiting for a Koru update; only a release older than the
one Koru names is refused, and updating the agent fixes it. When the agent's `--version` fails or prints nothing,
the row says so instead — *`kimi --version` failed, so the agent can't start
on this computer. Run it in a terminal to see why.* — because the version was
never the problem (Kimi's CLI under a Node.js too old for it is one way to
get there). Where Koru knows the command that fixes it, the row names it — Devin's
reads *Run `devin update` to update it.* for a version Koru does not support
yet, adding that the copy inside the Devin desktop app updates with the app,
and *Run `devin auth login` to sign in.* when it is signed out. The status reads what Koru's own checks found; **Refresh status** runs
them again, and the rows update when the answers arrive. The card's first line
counts them (*9 of 9 enabled*).

**Install an agent from its row.** When an agent is **Not installed** — or,
for Claude, when only `claude-agent-acp`, the program its chats run through,
is missing — and Koru knows the vendor's own install command, the row has an
**Install** button before its switch. Pressing it opens a terminal tab named
*Install Claude* (or the agent's name) that runs the command, so you see its
output and can answer anything it asks:

- **Claude**: Anthropic's installer — `curl -fsSL https://claude.ai/install.sh | bash`
  on a Mac or Linux, `irm https://claude.ai/install.ps1 | iex` in PowerShell on
  Windows — and then `npm install -g @agentclientprotocol/claude-agent-acp@0.76.0`,
  the chat program at the version Koru's Claude chats accept. When Claude
  itself is already installed, only the second command runs.
- **Codex, GitHub Copilot, Kimi, OpenCode and Qwen Code**: `npm install -g`
  with the agent's npm package (`@openai/codex`, `@github/copilot`,
  `@moonshot-ai/kimi-code`, `opencode-ai`, `@qwen-code/qwen-code`).
- **Grok, Antigravity, Muse and Devin** have no **Install**; their **Setup
  guide ↗** says how.

An npm command needs Node.js: where `npm` is not found, the tab says so and
points to nodejs.org instead of failing. When the commands finish, the tab
asks you to press Enter; it closes, and Koru checks the agents again, so the
row reads **Ready** without restarting Koru. Closing the tab early leaves the
installer running, and Koru checks again when it ends. Pressing **Install**
again while its tab is open brings that tab forward.

Koru looks for an agent's program on the `PATH` a new terminal would have,
even when Koru itself was started from Finder, the Dock or a login item, which
on a Mac get only `/usr/bin:/bin:/usr/sbin:/sbin`. On a Mac or Linux that is
Koru's own `PATH`, then the `PATH` your login shell sets up (`$SHELL -l`,
asked once when Koru starts looking), then the folders the agents' installers
use — `~/.local/bin` (Claude Code, Codex, Muse, Devin), `~/.opencode/bin`,
`~/.grok/bin`, and on a Mac Homebrew's `/opt/homebrew/bin` and
`/usr/local/bin`, where npm puts `node` and the npm-installed agents. On
Windows it is Koru's `PATH` and the `PATH` as Windows holds it now, so a
program installed while Koru is running is found without restarting Koru.
Claude Code is also looked for in `~/.claude/local`, npm's global folder
(`%APPDATA%\npm` on Windows) and WinGet's links. Everything Koru starts — an
agent's chat, its version check, a terminal tab, an **Install** tab — runs
with that same `PATH`, so a program that needs `node` finds it. A folder only
your interactive shell adds (`~/.zshrc`, `~/.bashrc`) beyond those is not
seen; put it in your login profile (`~/.zprofile`, `~/.profile`) instead. The
chat model picker uses the same words: an agent whose chat program is missing
reads **Needs attention** there too, not **Not installed**, and the picker
checks a missing agent again when you next open it.

**The order of the rows is the order agents are listed in everywhere** — the
chat model picker's agent column, the terminal's **Agents ›** menu, the
Default agent chips and the delegate dialog. It starts with Claude, then
the order above. To change it, drag a row by its handle — the same six dots
a paragraph has in a document, shown when you point at the row — and a line
shows where it will land; or click a row and press `Ctrl+Shift+↑` or
`Ctrl+Shift+↓` (`⌘⇧↑`/`⌘⇧↓` on a Mac), the keys that move a paragraph. `↑` and
`↓` move to the row above or below, and `Esc` lets go.
Turning an agent **off** hides it from the chat's model picker, from the
terminal's **Agents ›** menu, from the delegate dialog's agents and from a
canvas agent node's menu of agents. Nothing is
uninstalled or signed out, and a chat or a terminal session already on that
agent stays and keeps working — its own picker still shows it. Turning one
**on** does not install or sign in its CLI; **Install** and the setup guide
are for that.
Two other doors lead to this page: the **+** at the foot of the chat model
picker's agent column, and **Manage…**, the last row of the terminal's
**Agents ›** menu, under a rule.
**Default agent**, the first card on the page, chooses the agent a new chat
starts with: a row of chips, **Auto** first, then one per agent that is on,
each with its mark. **Auto** — the default — starts a new chat with the last
agent you used, as Koru always has. If the agent you chose is turned off or
not installed, new chats start as Auto would, and a line under the chips
says so (*Codex is turned off, so new chats start with the last agent you
used.*); turning it back on brings your choice back.
**Default permission for new chats**, a card on the same page, chooses the
mode a new agent chat starts in. **Supported agents** — the ones that can
approve safe actions on their own, Claude and Codex — offer **Manual** (the
agent asks before it acts: Claude's Ask first, Codex's Ask for approval),
**Auto** (Claude's Auto, Codex's Approve for me) and **Yolo**. **Other
agents**, which have no auto mode, offer **Manual** (OpenCode's Build, or the
agent's own default) and **Yolo**. **Yolo means the agent runs everything
without asking**: Claude's Full access where it offers it, Codex's Full access;
an agent that offers no full-access mode starts in Manual instead. Both are
Manual until you change them. A new chat starts from this setting rather than
from the mode you last used; changing the mode inside a chat changes that chat
only, `Shift+Tab` still never steps to Full access, and a branch of a chat
starts with no mode of its own.
**Restore defaults**, at the top of the page, turns every agent back on, puts
them back in the built-in order, sets the default agent back to Auto and puts
both permissions back on Manual, which
is how a new install starts. The choice belongs to **this computer**, because
the agents installed differ from one machine to the next, so it does not follow
you to another; a Koru older than this one ignores it.

**Voice input** is the last card on the **Editor** page, marked *Transcribed
on this device* — the point of the whole feature: voice is transcribed on this
device, and audio is not uploaded or retained. That is true because of how it is built
rather than because of a promise — the microphone is opened by a separate small
program that sends back only the words, so the sound never leaves it.

**Language** is *Detect automatically* by default, or one of eight languages
named in its own language. Detecting is the right answer for almost everybody;
naming one helps when you switch languages mid-sentence and would rather not
be guessed at.

**Microphone** is which microphone Koru listens to. **System default** is the
starting point and it means *follow whatever the operating system is using* —
change headsets and Koru comes with you. Choosing a particular microphone
instead pins it by name, so it is still the same one after a reboot or after
something else is plugged into a different socket.

The notification-area **Input** submenu lists the same microphones. Once voice
models are installed, Agent prepares the idle voice helper in the background so
that list is ready; preparing it neither loads a speech model nor opens a
microphone.

If the microphone you chose is not connected — a headset that is asleep, a
sound interface that is unplugged — Koru does not refuse to listen and does not
quietly change your mind. It uses the system default and says so, both here and
in the notification area: *Yeti Nano is not connected. Using the system default
until it is.* Plug it back in and it is used again without you touching
anything.

**Quality** is **Compact** or **High accuracy**, and the line under the row says
what the choice actually does rather than only what it is called. The
difference is not only the size of the download: with Compact the words appear
when you finish speaking, because that model transcribes a finished sentence;
with High accuracy they appear as you speak and are revised as you go. Compact
is the default and the lighter runtime; High accuracy is a bigger model that a
modest laptop may find slow. Setup installs both once, so changing this
preference later never stops to download another model.

**Shortcut** shows the chord that starts a dictation, and lets you choose what
it does. **Hold to talk** is the default — press and keep holding, and it stops
when you let go. **Toggle** starts on one press and stops on the next, which is
easier for a long dictation and for anybody who would rather not hold a key
down.

**Model** says whether both speech models are on this computer, and how big they
are together. If either is missing, **Install…** offers the remaining bundle —
about 532 MB for a first setup — and lists both models before downloading,
one line each with its size, publisher and licence, and any further credits
under it. Progress identifies model 1 of 2 and
model 2 of 2 and can be stopped; a model that already completed is retained, so
retrying resumes with only the missing tier. If the download
cannot be offered at all, the message says which of the reasons it was:
*Could not reach the model catalog* is your connection, *the model catalog is
not published at the address this build uses* is the build or a
`KORU_VOICE_CATALOG` you set, and *the model catalog could not be read* means
something answered with a file this build does not understand. **Remove** deletes
both; you can install them again afterwards without being asked to agree a
second time, because agreeing and having the bytes are two different things.

Language, quality, the microphone and the gesture **follow you** — they are
yours, not this computer's, and they arrive on any machine you sign in to. The
microphone is remembered by *name* for that reason: a machine that does not
have it falls back to the system default and says so, rather than silently
listening through something else. Whether a model is
installed is a fact about *this* computer, and it is read from the disk each
time rather than remembered, so deleting the cache is noticed rather than
believed.

If the section says voice input is unavailable, one of two things is true: it
has been switched off for this installation, or the program that does the
listening will not start. It says which.

**Nothing is left running that you cannot see.** Koru's three programs are the
window, the **Koru Agent** in the notification area, and the **Koru Store**
that holds your writing; the last two have no window of their own. Quitting the
agent stops the store as well, unless a window still needs it — and in that
case the store stops when you close the last window instead. A window you had
kept in the background closes itself if the agent it was waiting behind goes
away. Whatever order you quit things in, closing the visible ones leaves
nothing behind.

## Shells and agents

Koru runs terminal shells and coding agents as tabs, right beside your
documents. Press **+** at the end of the tab strip and choose **Shell** or
**Agent terminal**. It opens as its own tab and starts running: the one you
used last in this window, or else the first one installed. To choose another,
type *new shell* or *new agent terminal* and press `Enter`: a list opens with
System, PowerShell and Bash, or Claude, OpenCode, Codex, Grok and Kimi. Type a
running terminal's name to go back to it.

The list of agents holds only those that are turned on and installed on this
computer, then **Manage…**, which opens **Settings → Coding → Agent runtimes**
to turn the others on or install them. A shell that is not installed is shown
greyed out with *Not installed*.

**Projects**, the cube in the left navigator, shows your projects and the
sessions running in each. Click a session to open or focus its tab. Use the
**+** beside the heading — or click **No projects yet** when the list is
empty — to pick a folder and open it as a project. That folder is the project,
named after it, with no form to fill in. A Git repository opens on the page of its sessions; any other folder opens
on **New session**, where you choose the agent and whether it starts in *Chat*
or *Terminal*. A folder that is already a project is shown, not added again.
Right-click a project for **Shell / Agents** to start a session inside
it, **Change folder** to point it at another folder, or to rename or remove it.
A project whose folder is a Git repository also offers **New worktree**: give
it a name (it is the branch's name too), see where it will be made and use
**Change folder** to put it elsewhere, then choose the agent and where it
starts. Press **Create worktree** and the form becomes the list of what Koru is
doing: checking the name, fetching the base branch when it comes from a
remote, checking out the files (with a count, since a large repository takes a
while), and saving the worktree. The tab is named after the worktree while it
is made. If a step fails it stops there with Git's own message under it;
**Retry** tries the same worktree again and **Back to form** returns to the
form as you filled it in. Drag worktrees within a project or drag sessions
(AI chats and terminals together) within a worktree to arrange them manually,
or press **Ctrl+Shift+↑ / ↓** while focused in the list; new worktrees appear
at the top and new sessions append at the bottom. Right-click a project or
worktree for **Reset worktree order** or **Reset session order** once
customized. Drag a terminal session onto another project to move it there. Use
the filter button beside **+** (or **… → Hide inactive worktrees**) to hide
worktrees that have no active sessions; hidden worktrees collapse into a single
clickable count under their project and still appear when you type to filter
the sidebar.

While Koru looks for worktrees, the sidebar shows **Loading worktrees…**
under the project. After five seconds the message changes to **Still loading
worktrees…**. Names appear first, with status and session counts filling in
as they arrive. When you reopen a project, the previous list stays available
while the spinner runs. If the lookup fails, choose **Retry loading worktrees**.

**A tab that works in a project says which.** An agent or a terminal started in
a worktree is titled with it, as in *evernote / Claude*, and one in the
project's own folder with the project's name, so two worktrees running the same
agent can be told apart. Hover the tab for the folder.
Right-click a session for **Open in new tab**, **Move to new window**, **Move
to project**, or **Terminate**.

A session belongs to your machine, not to the tab. **Closing a tab leaves the
session running** — reopen it from **Projects**. Typing `exit` (or Ctrl+C)
ends the shell itself, and its tab closes. Close Koru and reopen it and your
session tabs come back, reattached, as long as the background Koru Agent kept
running. If it was stopped — a restart of the computer, a crash, or **Quit**
from the tray — the tab is still there, in the same place and the same folder.
A shell starts again by itself. An agent shows **Resume**, which continues its
most recent conversation in that folder where the agent can, and **Start new**;
nothing starts until you choose. If the resume launch fails, Koru tries a fresh
session once in the same tab and folder and shows a toast: “Session couldn't be
restored, starting a new one”. If that launch also fails, the error stays visible.
What was on the screen is not brought back. The composer (for sending a message to a
managed agent) is hidden until you need it — **Ctrl+Shift+U** shows it. A message you send to Codex while it is working is added to the turn in progress instead of being refused.

**A terminal's theme and font are yours to set, per agent.** Right-click a
terminal tab and choose **Terminal theme** (Light or Dark) or **Terminal font**
(a short list of monospaced families, or **More fonts…** for any font installed on your computer: search by name, and press Tab to include proportional fonts too). The choice belongs to that agent — every Claude tab, and
the next one you open, uses it — and **Default (Settings)** hands that part back
to the Settings page. Another agent's terminals are not affected.

**Links in terminal output open on click.** Hover a web address (`http://` or
`https://`), an explicit terminal hyperlink (OSC 8), or a `koru://` link to
underline it and preview its target, then click (or `Ctrl`/`⌘`+click) to open
web addresses in your browser and `koru://` links in a new Koru tab. Dragging
across a link still selects text instead of opening it.

**An agent in a tab has Koru's tools.** Claude Code, Codex, GitHub Copilot,
Qwen Code and OpenCode are started with Koru's own MCP server, the same
`koru-mcp` a chat's agent uses, so you can ask them to search, read and write
your documents and tasks straight away — no `mcp add`, nothing written into
the agent's own configuration. It is given to that one launch only: the same
agent started from another terminal is exactly as you set it up, and there is
nothing to remove later. Grok and Antigravity have no way to take a server
for a single launch, so right-click their tab and choose **Install Koru MCP**:
Koru runs the agent's own `mcp add` once, tells you when it is done, and the
next session you start there has Koru's tools. Choose it again after Koru
moves and it points at the new copy. Kimi has no such command, so its tab is
unchanged; for Kimi, *Manage documents over MCP* on the Welcome page shows the
command to add by hand.

### Handing a piece of work over

To hand over new work, use [**Assign to @**](#assign-a-document-paragraph-selection-or-task-to-a-bot)
on a document, paragraph, selection or task. This replaces **Delegate…**
and `/delegate`. A link from an older document still opens its original
run. You can read the results without starting anything.

#### Existing runs and schedules

Where the Agents view offers **Re-run**, you can start a new run from
an old one. The window first asks **When**. **Run once** is selected by
default. **Repeat** creates a routine. Nothing runs at the moment you
create it. Each later firing creates its own separately named run.

For a repeating delegation, choose **Hourly**, **Daily**, **Weekly** or
**Monthly**. Weekly rules offer Monday-through-Sunday chips, while daily,
weekly and monthly rules take a time in the format this device normally uses.
Monthly rules also take a day of the month. **This device’s local time** keeps
the wall-clock time with whichever device owns the routine; **Fixed time
zone** keeps it in the named IANA zone. The sentence below the controls is the
rule Koru will store.

**Advanced cron** is another editor for that same rule, not a second setting.
It accepts Koru’s supported five-field cron forms. In addition to the picker’s
forms, `*/5 * * * *` runs every five minutes and `5,30,45 * * * *` runs at
those three minutes of every hour. The standard `* * * * *` form runs every
minute and is rewritten as `*/1 * * * *` when you leave the field. Minute
steps and lists require `*` in all four remaining fields. A valid picker-shaped
value updates the picker; an interval or list leaves all four picker chips
unselected because none of them represents it. Choosing a chip deliberately
returns to a simple rule. The advanced value is rewritten in canonical form
when you leave the field. An
invalid partial stays in the field so you can correct it, leaves the last valid
rule intact, says what needs correcting, and disables **Create routine**.
Invalid times, monthly days outside 1–31, and invalid IANA zone names behave
the same way. Monthly days accept and display the current locale's digits.

The rest of the window asks the same four things for either choice.

**Objective** — what the agent should do, in your own words. It is several
lines: Enter starts a new one, and **Ctrl+Enter** hands the work over.

**Agent** — which agent runs it. Registered managed agents remain in the
list when unavailable: Checking, Not installed, Signed out, Unsupported, or
Check failed. Focus or click a row to read what to do next, then use its
**Retry** button after fixing the problem. An agent that can run managed
sessions but cannot safely accept delegated work says **Cannot delegate**;
choose another agent. Unavailable rows can be inspected but cannot be selected
or submitted. The list updates while the window stays open and keeps your
objective and attachments. A plain terminal-only agent is absent from this
picker; its ordinary **+ > Agents** row still follows its own installed check.

Kimi 0.42.0 and OpenCode 1.18.27 are available for experimental delegation
after those checks pass. Completion, approvals and cancellation are ready to
try; their native child-agent behavior remains unverified. If a run stalls or
fails, report the provider version, the action you attempted, and the visible
failure without including document content or credentials.

**Model** appears for agents that expose model choices; OpenCode is the first.
Its default is initially selected. Search by model name, ID or provider, or
browse the provider groups. The list includes free models and cloud providers
that OpenCode detects automatically. Changing the working folder refreshes
the catalog. **Refresh models** checks it again after an OpenCode configuration
change. An unavailable explicit choice must be replaced or deliberately reset
to the default before submission. Changing the agent clears the previous
agent's choice.

The run's **Overview** shows **Requested model** when you chose one. **Re-run**
preselects it, and resuming retains it. Model discovery does not send the task;
OpenCode must accept the model before the first prompt. A startup refusal keeps
the reason visible instead of silently using another model. **Activity** and
**Overview** show the failed stage, a recorded cause and recovery guidance when
available. Older failures with no recorded cause retain the stage-only message.

**Tab** and the arrow keys reach unavailable rows and Retry. If the content
does not fit the window, the wheel or scrollbar reaches every row and the
buttons; keyboard focus scrolls into view automatically.

**Working folder** — where the agent works. The list is your projects (the
same ones the Agents navigator groups sessions under) with, at the end, *a
folder Koru makes for this run* for work that belongs to no project. **Every
row says which folder it means**, under its name: a project shows its own
folder, and the last row shows the folder Koru makes each run's directory
inside. A project with no folder set shows no path and is greyed out saying
*No folder set*.

Koru's own folder starts inside this computer's temporary directory —
`%TMP%\koru-runs` on Windows, `/tmp/koru-runs` elsewhere — and each run gets
a directory of its own named after it, with the agent's working folder inside
that. **Change…** on that row opens a folder chooser, and what you pick is
remembered on this computer for every run after it. Koru checks the chosen
folder in the background and keeps the previous folder until the check succeeds.
If it cannot use the chosen folder, it says so and keeps the one you had.
Choosing again replaces a pending choice; a slower earlier check cannot replace
the newer one.
(Your projects' folders are not Koru's to move; those are set on the project.)

**Context** — what the agent is given. Whatever the gesture attached is listed,
and you can take any of it away with **Remove**. When the tab behind the window
is showing a page that is not already in the list, **Attach the open document**
adds it. For **Run once**, what is attached is captured the moment you press
Delegate: editing the page afterwards does not change what the run was handed,
and neither does deleting it. For **Repeat**, the routine keeps live pointers
to those documents and rows. Each firing captures what they contain then; a
source that no longer exists pauses the routine visibly instead of silently
using an old copy.

Below those, **What the agent may reach** says in one sentence what this run
will be allowed to open — the documents in this workspace and the results of
earlier runs in it — with a **Remove** beside it. Take it away and the run
reaches only what you attached above, and nothing else in the workspace.

If you opened this window with **Re-run**, everything above arrives filled in
from the run you started from — and every bit of it can be changed before you
press Delegate. If something that run was given has since been moved to the
Trash or deleted, it is left out and the window says so.

**Tab** moves between every control and **Esc** cancels. For **Run once**,
pressing **Delegate** sends the request; the window then says it has been
delegated and names the run. If another run is already working in the folder
you chose, it says so and names it — both will run, which is your call to make.
For **Repeat**, a required **Name** appears and is filled once from the first
line of the current objective. Editing either field after that does not change
the other. The name must be one non-empty line of at most 128 characters.
Pressing **Create routine** stores the named recurring intent and
the window says **Routine created**; there is no run yet to name or open. If
Koru cannot create either one it says so with the reason. Close the window
while it is still sending and the answer arrives as a notice instead. Until
that answer arrives, starting another delegation shows the current progress
instead of replacing the request that is still being created. A
routine error offers **Try again**, which replays the same request and
Routine identity so an answer lost after creation cannot turn one press into
two routines. A Run once error is Close-only: start it again from the form so
its context is captured once, at that new press, under a new Run identity.

While a create or Edit form is still being filled in, clicking the gray area
outside the panel closes it without saving. The outside click is consumed and
does not activate the document underneath.

The routine pill uses the routine name and clock icon. Renaming the routine
updates its label; pausing it replaces the clock with a pause icon, and
resuming restores the clock. Choose the pill to open the Agents column with
that routine selected; it remains selected even though the document is still
the active tab. Right-click it for the same Rename, Edit, Pause or Resume, and
Delete menu as the routine row. Rename edits the pill in place when the Agents
column is not visible.

### Finding routines

This section describes repeating delegations created with **Repeat**.
New Bot-created routines start on and are managed in the Bot’s **Routines**
context, described next; the ordinary controls below do not change a Bot
routine’s access.

#### A Bot’s routines

Open a Bot, open the context pane and choose **Routines**. All routines
appear in one scrollable list, with the next ones to run at the top. Each routine shows
its name, a switch and, while it is on, its next time. Paused routines say
**Paused**. Choose a name to see its schedule, next run and history. Use
**Run now** for a single run or **Edit routine** to change its settings.
Runs are grouped by day with the result or status beside the local time.
Choose a result to open it, or **Older history** for earlier runs. The
**…** menu contains **View metrics**, **Routine access** and **Delete routine**.
**All routines** returns to the list.

In the routine details, **Bot’s seen lists** shows what the Bot has already
reported, if it tracks those items. Each count shows how many items the list
contains. Choose a list to read or edit it, one item per line. The Bot shares
these lists across its routines. Removing an item can make it appear again
in a later report.

Choose **Add routine** in the Routines pane or from the **+** menu in the
Bot’s chat. Enter a name, a task and a schedule. Open **Model and effort** to choose
a model from the Bot’s provider and set the effort if the model supports it.
These choices apply only to this routine. Choose **Create routine** to turn
it on with default access. You can also ask the Bot to create a routine in
the conversation. Cancel closes the
form. A refused request keeps your entries for correction. If the answer is
uncertain, Retry checks the same request without creating another routine.

**Edit routine** in the Inbox, a result card, or the Bot’s routine details
opens the routine settings. Choose **Hourly**, **Daily**, **Weekly**,
**Monthly**, or **Advanced** for a five-field cron expression. The summary
shows when the routine runs and its time zone. Model and effort apply to
this routine within the Bot’s provider account.

The switch beside **Edit routine** pauses or resumes the routine immediately.
The switch displays the state confirmed by the Bot. Open **Result priority**
to choose High, Normal, or Low. Choose **Edit** on the instructions preview
to open the full text in an autosaving tab.
If you change the schedule, name, priority, or model first, the action reads
**Save and edit instructions**. The tab opens after those settings save.

The sidebar shows one row per Bot, with its latest main-chat reply beneath the
name. An accent dot means an unread main-chat reply, a pending routine result,
or an open request. An open request replaces the preview with **Needs you**.
Select the Bot’s name above the chat and choose **Threads** to open its
other conversations. Routine history stays in **Routines**. Later runs
reuse the same routine conversation.

- **Turn on or pause.** Use the switch. It reads *Turning on…* or *Pausing…*
  until the computer that owns the routine confirms, and only then shows the
  new state. If the change is refused, the row says why. Pausing does not stop
  a run that has already started.
- **Run now.** Requests one occurrence without changing the routine's on/off
  setting. Its actual progress and answer appear in the routine's history.
- **The routine name** opens its timing and history. The editor shows the time zone.
  *Time zone* is this computer’s zone when this computer owns the routine, and
  *Owner local* otherwise.
- **Edit routine** changes the name and the time in one save. It works while
  the routine is on or paused; while it is on, the new time applies right away.
  Use **Edit** beside the instructions to edit the task.
- **Routine access** shows the current grants and the access at setup.
  **Change access** is available while the routine is paused. A new routine
  starts with the default access: it asks before editing pages it did not
  create or was not given. The other choice lets it edit any page in the Bot’s
  home workspace.
- **History** lists each occurrence's actual progress, answer, missed time or
  busy outcome. **Open conversation** opens the routine's persistent thread.
  Missed runs are not caught up.

Archiving a Bot or moving it to Trash pauses its routines first. Moving a
Bot to Trash closes its tabs and shows a notification with **Restore**.
After you unarchive or restore the Bot, its routines stay paused until
you turn them on.

In the Windows cloud preview, choose **Cloud** when creating a Bot or in
its settings. Sign in to Koru Cloud if prompted. For a new Bot, Koru
creates it on this device first, then lets you review the move. The chat
composer stays at the bottom of the chat while move updates are visible,
even before your first message. It stays locked during the move and unlocks
when the move finishes or fails. Koru checks progress automatically.
Only development builds offer **Local VM**. **Move local** returns a cloud Bot
to this device and remains available in all channels that support cloud Bots.

Cloud chat accepts text and links. Images and files stay on your device.
If you paste an attachment, send its text or link in a separate message.
You can keep using the same conversation.

In a direct chat, a cloud Bot can use connections available to its signed-in
provider. For example, a Bot with a Google Drive connection can try to read
a private Sheet in Light or Desktop mode. The provider account still needs
access to that file. Send `Koru connections` to check connections without
sending a model prompt. Codex lists apps with callable tools. Claude lists
connected servers. Grok lists enabled user MCP servers in the VM and can
discover additional managed tools during chat. On Windows, the tool picker
checks both Cursor and Grok settings and respects Grok's disabled servers.
A connection in the list does not guarantee access to a particular file.
If Codex asks for browser sign-in, complete it with the provider and try
again. An approval in chat cannot complete sign-in.

**Ask first** lets you review account tool calls. **Full access** lets the Bot
use those tools without asking, including calls that can change data or use
credits. These connections are for direct chat only. In Light mode, send
`Koru public check: https://example.org/` to check a link without signing in.

Hover over a cloud Bot’s avatar in the expanded Bots list to see **Cloud · Light**
or **Cloud · Desktop**. Open the Bot’s **…** menu or right-click its row and
choose **Take control** to open the viewer or bring it back to the front.

You can also select the desktop thumbnail beside the Bot’s name in the
context pane. It keeps the last picture while the viewer is open and
resumes updating when you close the viewer.
Light Bots have no desktop to preview.

Open the **Agents** column and look under **Routines**, beside the
Projects and Runs sections. Each routine is labeled by the name you gave it.
Open its fold to see its rule in ordinary words — for example, *Every weekday
at 09:00* — when it will fire next, which device owns it, and whether
it is active, paused, or waiting for an ownership handoff.

Runs that a routine actually started sit under that routine. Choose one to
open the same run view you would reach from the Runs section. A busy or missed
occurrence is recorded as a skip and does not pretend that a run exists, so it
adds no child row. A routine with no firings simply has no run children.

Point at a routine or any of its rule/next/owner/state details and press `F2`,
or right-click and choose **Rename…**, to edit its name in place. `Enter`
saves and `Esc` cancels. Empty names, names over 128 characters, and control
characters are refused beside the field. A fired Run child remains a Run and
the Routines heading remains a heading; neither can rename its parent.
Routines owned by another device show where they must be managed instead of
pretending the action can work locally. Choose **Edit…** to reopen the same
delegation form in fixed Repeat mode. It starts with the routine's complete
stored request: name, objective, agent, model, working folder, context, reach,
rule, and time-zone choice. Those exact choices stay selected and **Save
changes** remains available if their provider, model catalog, or folder is
temporarily unavailable; a routine that cannot fire pauses visibly instead.
Saving affects only future firings; runs already made keep what they were
given. Cancel or a refusal changes nothing.
If another update made the form stale, Koru asks you to close it, review the
current routine, and try again instead of combining the two edits.
An active routine's menu offers **Pause**. This stops future firings but does
not cancel a Run that was already started. Any paused routine offers
**Resume**, whether it was paused by you or because a provider, folder, or
context was unavailable. Resume starts with the next future occurrence; it
does not make up occurrences that passed while paused. If the unavailable
thing is still unavailable, the next firing can pause the routine again.
Choose **Delete…** to stop the routine permanently. The confirmation defaults
to **Cancel** and explains that future Runs stop, existing Runs remain, and the
routine cannot be restored. Confirming removes the routine row; its existing
Run children remain available under Runs with their original provenance. It
does not put anything in Trash.

Routine parent rows can be selected together with Ctrl-click or a Shift
range. Run and Routine selections remain separate. A same-state local
selection offers **Pause** when every routine is active or **Resume** when
every routine is paused, plus **Delete…** for the complete set. Mixed active
and paused selections offer Delete only; Rename and Edit remain single-
routine actions. Bulk Delete asks once, defaults to Cancel, stops future Runs
for every confirmed routine, and preserves all Runs already made.

If only part of the
catalog could be read, Koru keeps the routines it did receive on screen and
says that the list is incomplete. Loading, failure, and a genuinely empty list
are also named separately.

### Following a run you handed to an agent

You handed a piece of work to an agent and walked away. **The Agents column
lists the runs of the workspace you are in**, under *Runs*,
newest first, named by what you asked for. Choose one and it opens in a tab
with four views:
newest first.

**Every run has a name of its own** — two words, like *sunny-otter* or
*copper-wren*. It is not something you type: Koru works it out from the run
itself, so the same run is called the same thing on every one of your
machines, and you can say it out loud to somebody. It is the name in the
runs list, on the run's tab, and at the top of the run's views. What you
actually *asked for* is on the Overview, where it has room to be read.

Choose a run and it opens in a tab with three views:

- **Overview** — where it got to and what it is waiting for, the machine
  running it, what you asked for, the working folder, everything you gave it
  and whether each of those is still there, and what it cost: time actually
  working, tokens, steps, tool calls and how often you stepped in. A number
  nothing reported reads *not reported* rather than nought.
- **Activity** — everything it did, newest first, one sentence a step. You
  should be able to work out what happened without opening the terminal; if
  you cannot, that is a bug worth reporting. A run started by a routine has
  one provenance line above those steps saying that it was a routine run,
  with the routine's stable id, the exact occurrence time in your local date
  and clock format, and the routine revision at that occurrence. That line remains
  when Activity is empty and when you load earlier steps. A direct **Run once**
  has no routine line. The line describes this historical firing; it does not
  reinterpret it through a recurrence rule you may have edited since.
  **A step where tool calls failed says which ones, and why.** Under
  *6 tool calls, 2 of them failed* there is a line per kind of failure —
  *Running a command — reported an error, 2 times*, *An MCP server's tool —
  was not allowed to run*. The tool is named by what kind of thing it was
  rather than by the agent's own name for it, and the reason is one of five:
  it was not allowed to run, it was stopped before it finished, it ran out of
  time, it reported an error, or *failed, and the agent did not say how* —
  which is what you get when the agent's answer was not something Koru could
  make sense of. **Koru will not guess, and it will not quote.** What the
  command was and what it printed stay in the session; the run's history
  never holds them. Runs from before this was built show the counts on their
  own, with nothing under them.
- **Result** — what it handed back. A run that finished without registering
  anything says so; it never reads as a delivery. **Press a result to open
  it**, and it opens **as its own tab**, the way every other document in
  Koru opens — named after the result, so you can find it in the strip, put
  it beside something else, and keep it open after you are done with the
  run. The run stays on its Result view, exactly where you left it. If the
  result is Markdown — and an agent's answer usually is — it opens **in
  Koru's own document view**, the same one your own pages open in: real
  headings, real bullets, real links, code in code type. It opens
  **read-only**. You can select text and copy it, and `Ctrl+F` finds inside
  it, but you cannot type into it, and it is **not** added to your library —
  it is a page made from the result and thrown away when you close the tab.
  Anything that is not Markdown is named instead: what kind of file it is,
  how big, and what it was called. A result whose content is on another
  machine says which one, and says it without pretending to fetch something
  it cannot reach; one with nothing in it says that rather than showing you
  a blank page. Pressing the same result again brings you back to the tab
  that is already open on it rather than opening a second one.

  **To change one, press Edit.** The page is replaced by the result's
  Markdown in a box you can type in, and the control below reads **Save as
  version 2** (or 3, or 9) with a line saying that the version you opened
  stays exactly as it is — saving a result adds a version, it never rewrites
  one. **Stop editing** puts the page back. The version history is in the
  **Artifacts** column.
- **System prompt** — the instructions every delegated agent is given before
  your objective, so you can read what the agent was told without going
  looking for the file. They are shown **as a document**, because that is
  what the file is. The file it comes from is
  `docs\prompts\delegated-agent.md` beside `koru.exe`, and the tab names it.
  **It shows the instructions as they stand now, not a copy of the ones this
  particular run was handed** — the tab says so in its first line — so if you
  edited the file after this run started, what you are reading is your edit.
  It also says whether the text is your file or Koru's built-in copy, and if
  an edit of yours could not be used it says that here too, with the reason.

  **You can change them here.** **Edit** opens the instructions in a box you
  can type in; **Save** writes them back to the file above, and every run you
  start after that reads the new text. Save stays dark until you have changed
  something, and a save that fails says so and leaves the file exactly as it
  was. If Koru's built-in copy is the one in force there is nothing to edit
  and nothing to save — the tab says so, and offers neither. What you type is
  what gets saved: Koru writes the document back in its own Markdown, which
  is the same text the tab was showing you.

  The note in `<!-- ... -->` at the top of the shipped file is shown in
  lighter type. It is a message to whoever edits the file rather than an
  instruction to the agent — but the agent does receive it, so Koru does not
  hide it.

**Taking the session, and ending the run, are different things.**

- **Take the session** waits for the agent to finish the step it is on, then
  hands you the session. **End the step and take the session** does not
  wait — the step it is working on stops now. *Both of them leave the run
  running.* When the session comes to you it opens as an ordinary session
  tab: type in it as you would in any other.
- **Give the session back** hands it to the agent, which carries on with
  what you asked for.
- **End the run** is the other thing entirely. The run is over: it cannot be
  resumed, and whatever it had not finished will not be produced. It is the
  red one, it sits on its own at the bottom, and it asks first — and that
  question has no default answer, so pressing Enter does nothing until you
  choose a button.

Every one of those says what it would do in a line underneath it, before you
press it.

#### Watching the agent work

**A run's session sits underneath the run in the Agents column**, not down in
*Unassigned* with the sessions you started yourself. Click it and the agent's
chat opens and keeps moving as it works.

**It is read-only, and it says so.** There is no cursor and nowhere to type,
because the agent has the session — a line at the bottom of the chat tells you
that rather than leaving you wondering why the keyboard does nothing.

At the foot of the chat there is one button: **Take the session**. Pressing it
asks the agent for the session at the end of the step it is on — exactly the
same as asking from the run's Overview, and, like that one, **it does not end
the run**. While you are waiting the button goes and the line says the session
comes to you when the agent finishes its step. When it does, the same tab
becomes an ordinary session you can type in; give it back and it goes quietly
back to being something you are watching.

**Rating a run** is one press — good or not good — on a run that is over.
It is never asked for and never in the way; an unrated run is perfectly
normal. You can add a note afterwards if you want to; the note stays with
the run and is never counted or sent anywhere.

**On another device** you can follow the whole run — status, activity,
result, the machine running it — and there is nothing to press. Only the
device actually running the work can act on it.
#### The pill it leaves behind

Older documents can have a link to a delegated run at the end of a
paragraph or on a task. Select the link to read the recorded run.
The link stays attached to that run even if you assign the same
paragraph to a Bot later.

The pill says **Delegated run** for a moment, then starts saying how the run is
going: *Starting…*, *Working…*, *Needs you* when the agent is waiting on an
approval or an answer, and then *Finished*, *Failed* or *Stopped*. **On any
device other than the one doing the work, it also names that device** — for
example *Working… · Studio* — so you always know where the run actually is.

**It stays after the run is over.** A finished run's pill still says *Finished*
months later, and clicking it still finds the run: it is a record of who did
what, not a progress bar that disappears. Deleting the line the pill is on
never deletes the run — removing a run is its own action.

A pill Koru cannot resolve yet — a run on a device you have not synced with —
simply reads *Delegated run* rather than looking broken, because the run is
real and somewhere else.



#### Asking for the same work again

When a run is over — **Finished**, **Ended** or **Failed** — there is a
**Re-run** button on that line. Press it and the ordinary delegation window
opens filled in from that run: the same objective, the same agent, the same
working folder, the same attachments and the same reach. Change whatever you
like and press **Delegate**, and Koru starts a **new** run. The old one is not
touched, and closing the window without pressing Delegate changes nothing at
all.

Two things are worth knowing. The attachments come back as the *pages
themselves*, not as the versions the first run was handed — asking for the
same work on the same page means the page as it is now. And if something that
run was given has since been moved to the Trash or deleted, it is left out and
the window says so, because a run cannot be started with material that is not
there.

**Re-run is not Resume.** Resume continues *the same run* and only ever
appears on a run that was interrupted; Re-run appears only once a run has
ended, and makes a separate one. You will never see both on the same run.

### Shared instructions for Koru AI sessions

Koru supplies a common orientation explaining the workspace, session mode, and
how to find available Koru tools. Its shipped copy is
`docs/prompts/session.md` beside the application (on macOS, under
`Contents/Resources`). It is separate from a Bot's Role and from the delegated
artifact instructions below. Editing instructions does not grant additional
tool access.

When you assign work to a Bot, Koru also supplies
`docs/prompts/assigned-bot.md` from the installation. It tells the Bot how
to use the selected text and the background documents you supplied. By
default the Bot leaves the source text intact and tasks unchecked. The
file also explains how to report completed work. Updates can replace this
installed file. The override locations below apply to `session.md`.

To keep your own version across updates, copy that file into the `prompts`
folder beside `preferences.conf` and edit it as UTF-8:

| Installation | Override file |
| --- | --- |
| Windows | `%APPDATA%\koru\prompts\session.md` |
| macOS | `~/Library/Application Support/koru/prompts/session.md` |
| Linux | `$XDG_CONFIG_HOME/koru/prompts/session.md`, or `~/.config/koru/prompts/session.md` |
| A separate `--root` | `<root>/settings/prompts/session.md` |

Koru reads this override before the installed default. Removing the override
returns to the shipped instructions. The file must contain text, be valid
UTF-8, and be no larger than 64 KiB. An unreadable or invalid file falls back
to the compiled default; Koru does not rewrite your file. Ordinary AI chats,
native Bots and managed Agent sessions show a notice for that fallback;
artifact sessions currently record it in their logs.

API chat requests read the instructions for each request. Managed agent
sessions retain the instructions sent with their initial input; start a new
session to use an edit. Each new Bot execution captures the current instructions,
including a later Routine firing in the same conversation. An uncertain retry
retains its original instructions. Raw Shell and raw CLI terminals receive no
injected prompt. The Runs **System
prompt** editor continues to edit the separate artifact instructions below.

### The instructions a delegated agent starts with

When you hand a piece of work to an agent to do on its own (delegated runs,
being built), the agent reads a short set of instructions before your
objective: where the context you attached is, where to put its results, that a
result only counts once it has been registered, and that it must not start
agents of its own. Those instructions are a plain text file you can open and
edit: `docs\prompts\delegated-agent.md` in the folder Koru is installed in,
beside `koru.exe` (on a Mac, inside the app under `Contents/Resources/docs/`).
Edit it in any text editor and save it as UTF-8; the next run you start uses
what you wrote, exactly as written — Koru does not check or correct it. The
only times it falls back to its built-in copy are when the file is missing,
empty, cannot be read, is not UTF-8 text (an editor that saved it as UTF-16,
say), or is larger than 64 KiB — and for everything except *missing*, the run
tells you the file was not used and why. Delete the file to go back to the
built-in instructions; an update puts the shipped copy back beside the others.

**To see what the instructions currently say**, open any run and choose its
**System prompt** view: it shows the text that is in force, whether it came
from your file or from Koru's built-in copy, and where the file lives. You do
not have to restart Koru after editing — the next run you start reads the file
again.

**You can also edit them from there**, without leaving Koru: press **Edit**,
change the text, press **Save**. Koru writes the file above and the next run
reads it. Two things it will refuse to save, because a run would refuse them
too: instructions with no text in them, and instructions over 64 KiB. Either
way nothing is written and the file stays as it was.

## What a delegated agent handed back

The left navigator's last mode — the tray icon, after Agents, or
**Alt+6** — is **Artifacts**: everything the delegated runs in this
workspace produced, newest first.

Each primary row is the latest **result** — the thing you named, or the thing
an agent named when it saved one — with a file icon and version suffix, such
as **Dad Joke - 1.0**. Click that row to open the artifact. If it has older
versions, use the small caret to reveal them; the latest version is not repeated
underneath. Click an older version and Koru writes out where it came from, in
words:

> Version 3 came from run 9f2c11ab, 2 hours ago.
> It was built on version 2.
> Run 41d0e7c2 used it as input.

That is the whole of provenance — no diagram to read. A result with a long
history shows a screenful of older versions and an **N earlier versions** line;
click it for the next page. Opening a result never gets slower as it
accumulates versions.

### Reading a version, and revising one

The primary row opens directly. Under an older version's provenance sentence,
**Open** does the same. The artifact opens as a tab and the Artifacts column
stays on its list. If the version is Markdown, Koru draws it the way it draws
any document; anything else is named rather than drawn — what it is, how big,
what it was called — and a version whose content is on another machine says
so.

When its producing Run still exists, the artifact tab has a robot icon
immediately left of **Edit**. Click it to open that Run. A Run in Trash is still
reachable; after it is permanently deleted, the icon disappears while the
artifact remains readable. A version registered by hand has no Run icon.

**Edit** opens the same document page for typing, and the control becomes
**Save as version 4** — with the number it would actually make. The line below
says the rest out loud: *this makes version 4; version 3 stays exactly as it
is.* That is not a caution, it is how results work. **A version is never
changed.** Saving adds one to the family, and the new version's own provenance
sentence says it was built on the one you started from, so the history of a
result reads as the history of your thinking about it.

### Files the agent wrote but never handed back

An agent saves its work in a folder of its own and then **registers** what it
means to give you. Anything it wrote and did not register is not a result —
and that is the most common way a run disappoints you, so Koru shows it
rather than hiding it.

Under **Not results yet**, grouped by the run that wrote them, are those
files. Each has a **Register** at the right of its row: click it, and the
file becomes a result and moves up into the list above. One click, no
questions — the name it had is the name it gets, and registering the same
file twice does not make two of them.

A run that finished without registering anything says so under its heading,
and tells you how many files it left you can register. If it left none
either, it says that too — the run genuinely produced nothing, and that is
worth knowing rather than guessing at.

If Koru will not register a file, it says why on the line underneath: the
file changed while it was being registered (write it fully, then try again),
it is no longer inside the run's results folder, the folder itself is gone,
or the result it belongs to has been retired and takes no new version. Click
**Register** again once you have dealt with it.

### A result whose content is on another computer

Results are kept on the machine that made them. If you are looking at one
whose content is not on this computer, the row is dimmed and the line under
it says the content is elsewhere — with the machine's name when Koru knows
it. You still see what it is, how big it is and when it was made; you cannot
read it here until Koru's syncing of results ships.

You can walk the whole column with the keyboard: **↓** and **↑** move,
**→** reveals older versions and steps into them, **←** closes the history,
**Enter** opens the primary artifact or chooses the older-version action you
are on — including Register — and **Esc** hands the keyboard back to what you
were writing.

## Canvases

A **canvas** is a surface you lay cards and pictures out on, rather than a page
you write down — and where you build a small chain of agents that writes a page
for you.

- **Making one.** Type *new canvas* on a new tab, or choose **New canvas** in the empty
  Canvases section. It is made the moment you choose it — unlike a new page,
  which waits for your first keystroke — at the top level of the workspace,
  untitled, and opens in a tab of its own.
- **Finding one.** The Explore column's seventh icon, or **Alt+7**, shows
  **Canvases**: every canvas in the workspace in one flat list. Canvases hold no
  pages, so nothing nests there. The Documents section lists pages only. The
  canvases you opened lately are also under **Recent** on a new tab, and typing
  *new canvas* there makes one.
- **Opening, moving and binning one.** Click its row to open it; drag the row
  onto a pane to open it there, or onto **Trash** to bin it. The list is not
  reordered by dragging — the order is the order they were made. A canvas tab
  wears the four-squares icon, comes back after a restart like any tab, and can
  be pinned; it does not pop out into a window of its own yet.
- **Renaming one.** `F2`, the tab's **Rename…**, or **Rename…** on its row: the
  same name box a page has. The new name reaches the tab, Explore, the recents
  and search the way a page's does.
- **Moving around.** Drag empty space to pan; the wheel scrolls (`Shift` +
  wheel sideways). `Ctrl` + scroll, a touchpad pinch, and `Ctrl+=` / `Ctrl+-` /
  `Ctrl+0` zoom the canvas around the pointer — from 10 % to 400 % — and leave
  the window's zoom alone. A second `Ctrl+0` at 100 % fits everything in view.
- **Cards.** Double-click empty space, press **Add card** on an empty canvas,
  or press `Enter` with nothing selected: a small dialog asks for the card's
  text. `Enter` starts a new line; `Ctrl+Enter` or **Save** makes the card
  where you double-clicked; `Esc` or **Cancel** makes nothing. Double-click a
  card (or select it and press `Enter`) to change its text the same way.
- **Arranging.** Drag a card to move it; drag its right edge to change its
  width. The arrow keys nudge the selected card (`Shift` for ten pixels) and
  pan when nothing is selected; `Tab` walks the cards. `Delete` deletes the
  selection. Every gesture is one `Ctrl+Z`; `Ctrl+Y` or `Ctrl+Shift+Z` brings
  it back. `Esc`, or switching away from the window, cancels a drag in flight.
- **The right-click menu** (or `Shift+F10`, or the Menu key) adds a card, a
  **start node**, an **agent node** or an **output node**, or inserts an image;
  over a card it edits, connects, restacks or deletes it.
- **Arrows.** Drag from the small circle on a card's right edge onto another
  card, or choose **Connect to…** and click the card to connect to.
- **A chain of agents.** Add a start node, one or more agent nodes and an
  output node, and connect them in that order. An agent node asks for its
  instruction when you add it, and starts with the agent you last delegated
  to; its header opens a menu of the agents ready on this computer, in the
  order set on **Settings → Coding → Agent runtimes** and without any you
  have turned off there (a node already set to one still runs it). An output
  node asks for the title of the page it will write. Press **Run** on the start
  node to run the chain; each node shows where it is, and **Stop** stops it.
  When the page is written, its title appears on the output node — click it to
  open the page. **Place on canvas** copies an agent's result out as a card.
- **Answering an agent.** When an agent needs approval or a reply, its card
  shows **Needs you** and **Respond…**, with **Stop** still available. Click
  **Respond…**, or select the card and choose it from `Shift+F10`. Koru opens
  the run and requests control at the agent's pause, then opens its session
  with the question, approval choices and reply box. Answer there. On the run
  tab, choose **Give back control** so the chain can continue. If the question
  has already cleared, the run opens without taking control. Runs on another
  device retain the run view's guidance about where they are executing.
- **Pictures.** Drop image files on a canvas, paste one with `Ctrl+V`, or
  choose **Insert image…** from the right-click menu. Pasting *text* onto a
  canvas does not make a card yet.

## Documents

Choose **Document** on a new tab to begin a new page. The first text
you type or paste is kept in its draft while Koru creates the saved document.
Native composition finishes before that handoff; you do not need to type an
extra character to save the completed input. If creation fails, the draft stays
open. Closing it, hiding the window, or switching workspace/profile waits for
that writing to be transferred. A message explains the refusal; retry the
action after creation succeeds. An untouched draft can be closed immediately.
The content present at that first handoff becomes the document's opening
baseline; later edits use ordinary undo.

Type `@` and start writing a document title. The text beside the caret filters
the shared search index while the popover lists every matching document as a
separate row. It starts in the current workspace. Press **Ctrl+Space** while the
picker is open to include every active workspace without clearing your query;
archived and deleted workspaces stay out of the results. Pick a result to insert
the pill. **Clicking that pill opens the document.** The empty-query list shows
this window's recent documents, or the current workspace's document list when
there are no recents, and always offers **Add new document**. With a typed
query, that action creates the page with the query as its title, replaces the
authored `@query` with its pill, and opens
the new page.

**Type `#` to link to a heading rather than a whole page.** With a document
highlighted, `#` swaps the list for that document's headings, indented by level;
what you type after the `#` filters them. Choosing one makes a pill reading
`Page#Heading`, and clicking it opens the page scrolled to that heading with the
row briefly highlighted. Backspacing over the `#` goes back to the document
list, on the row you left. `@#` with nothing typed before it offers the headings
of the page you are already in, which is how you link to a section further down.

If a page has no headings the list says so, and pressing `Enter` there makes an
ordinary link to the page — nothing is lost by having tried. A heading you typed
a moment ago may take a second to appear, and the list says *Indexing…* while it
does.

The caption follows both halves: rename the page or retype the heading, from any
window, and the pill catches up within a couple of seconds.

If the linked page later moves to Trash, its pill changes from the page icon to
a trash icon. The pill remains clickable: it opens that workspace's Trash view
on the deleted page so its contents can still be reviewed.

**Move a selection to another document with the same `@`.** Select whole rows
(Shift+↓, or drag in the gutter) and type `@` — or right-click the selection
and choose **Move to document…** (a text selection within one line works too).
The same picker opens, with its own search box — already holding the text your
selection started with (the words you selected before extending across blocks,
or the first selected line), so a document with that name surfaces at once;
type to replace it. Pick an existing document and the selection moves to the
**top** of it; type `#` to place it **under a heading** instead; or choose
**Add new document** to create the destination named by the box and open it —
or press **Ctrl+Enter** to move without following: the pill lands, the new
document waits in the sidebar, and you stay where you were. **Shift+Enter**
also stays, and creates the new document as a **child** of the one you are
on — a sub-page. With nothing
typed, the list shows your recently opened documents. Extending a text
selection across blocks and shrinking it back also returns the exact text
selection you started with. Where the selection was, a document pill remains — the trail back — and for
a heading it deep-links there. The content is written to the destination, and
confirmed on disk, *before* anything leaves the source: if the move fails
half-way you may find a copy at the destination, never a loss. `Ctrl+Z` in the
source brings the moved content back (the destination keeps its copy — undo
does not cross documents). Moving works across workspaces; `Esc` abandons the
move untouched.

Matching is the same as global search: it is case- and accent-insensitive,
multi-word queries require every term, exact and prefix matches rank first, and
longer terms allow the same limited typo correction. The picker constrains those
results to live document titles. If several documents are called `Hello`, each
has its own row and path; choosing one stores that row's stable document id, not
the text `Hello`.

A document is the same editor you already know. Every line is a row, `Enter`
makes the next one, and all the formatting works. What differs is the furniture:
there is almost none. No toolbar — the page starts at the top of the window —
and no checkboxes, because a document's lines are paragraphs rather than tasks.

**The first line is the document's name.** Click it and type: it is an ordinary
line, so you can select it and undo in it. It takes no **formatting** — a bold
half-title is something a tab label and a tree row would draw as plain text
anyway — so no bar appears over a selection there. **A code block is the same**,
for a different reason: its colours come from the language, not from marks you
put on it. It is *not* an ordinary
line for anything structural — `Enter` in it moves down into the body rather
than splitting the document in two, and it cannot be deleted, dragged or
indented. Renaming it renames the document everywhere: every pill pointing at
it, every tab, every window.

**It does take an emoji**, all three ways: `:smile`, `Ctrl+Shift+Space`, and
`/emoji`. An emoji is a
character, so a name carrying one is still a name. **A leading emoji becomes the
page icon** in the library and the tab strip, and is not repeated in those
labels — so `💻 Pricing` shows a laptop icon beside "Pricing", not the document
glyph and then another laptop. An emoji mid-title stays in the name. The F2 page
icon still applies when the title has no leading emoji. `@` stays refused for
the same reason bold is: a contact is a *pill*, anchored to a character, and a
name is drawn as plain text in every pill pointing at it, so it would show as a
stray glyph there.

**It also takes the document's own attributes.** `/attr`, `/tag`, `/color`,
`/due`, `/priority` and `/task` all work with the caret in the name, and what
they set belongs to the **document** — the same thing the **Attributes** submenu
on the sidebar's `…` menu writes, from the other side. So `/` on that line
offers seven things: those six and `/emoji`. **`/task` on the name makes the
page itself a task** — the page is the task's content, and it is completed
explicitly rather than by a checkbox, because a page has none. The chips appear after the name, exactly as
they do after any other line — and they are clickable there in the same way, so
a document's due date or tag can be changed by pressing its own chip. (A `#`
typed mid-name is still just a `#`: the
tag shorthand stays out of the title, where the name is short and every word
is part of it.)

**Skin tones.** The emoji picker shows one cell per emoji (default tone). A
short click inserts your preferred tone when the emoji supports one. **Hold** on
a tone-capable emoji in the picker — or on one already in the document — to open
a strip of variants; picking one inserts or **replaces** it and remembers that
tone for next time until you change it again. Selecting only emoji does not open
the formatting bubble (marks do not apply). The preference lives with you
(`preferences.conf`), not in the document.

**The tab and the tree catch up when you leave the line**, not as you type. A
tab that changed width under the pointer, and a tree that re-sorted itself while
you were looking at it, for a name half written, was worse than a moment's wait.
The document itself is saved on every keystroke as always — it is only the two
lists of names that hold on.

### Find and replace in this document

Press `Ctrl+F` to open a small search panel at the top-right of the current
document. It aligns to the page edge in Page or Narrow layout and to the window
edge in Full width. The query is focused immediately with its text selected, so
you can step through matches right away or start typing to replace it. If text
is selected in the document it becomes the query; otherwise the tab remembers
its last query and matching options. Search covers the visible title, prose, lists, tasks, quotes, code,
rendered table-cell text, and inline-object labels, including linked document
titles. Each matching inline object counts once and is highlighted across its
icon and label. Its label stays searchable
when its title arrives or changes while Find is open. Search also includes
words read from pictures when available; it does not open linked documents to
search their contents or search collapsed rows. Replace skips inline objects
and words read from pictures, preserving their references and image content.

Matches update as you type and use the selected caret colour. The active match
briefly grows by 2 px and darkens, and the document scrolls just enough to show
it. Use `Up` / `Shift+Enter` for the previous match and `Down` / `Enter` for the
next; the arrow buttons do the same. Each step brings the active match into
view, including inline objects above or below the current viewport.
Stepping beyond either end wraps and says
**back to top**. **Match case** and **Whole words only** are under `Aa`; this
panel and Replace are mutually exclusive.

Choose Replace, press `Ctrl+H`, or use `Ctrl+Alt+F` when the keyboard layout
delivers that chord. (`Ctrl+Alt` can be AltGr on Windows, so `Ctrl+H` is the
reliable shortcut.) Pressing `Ctrl+H` again hides Replace. `Enter` in the
replacement field replaces the active match and advances; `Shift+Enter`
replaces it and moves backward. On an empty replacement field, `Backspace` or
`Shift+Tab` returns to Find and hides Replace. With Replace open, `Tab` from
Find moves to the replacement field and selects any replacement already there.
`Ctrl+Enter` replaces every current match. Replace All closes the panel,
selects the inserted text at the current match, and shows **Replaced X
matches — Undo**. Undo is checked against the current text first, so a peer's
intervening edit is never partly overwritten.

Each single Replace is its own ordinary document undo step. After the panel is
closed, successive `Ctrl+Z` presses follow those replacements backwards: each
restored word takes focus with the caret immediately before it.

`Esc` or Close closes local search and leaves the active match selected. A click
outside closes Find and acts at the position you clicked, without first moving
the page to the active result. Reopening the tab's search remembers the query
and options but starts with Replace collapsed.

To add a picture, type `/image` on its own line and pick one off disk, drag a
file onto the window, or **copy image(s) anywhere and press `Ctrl+V`**. A paste
lands each picture as its own row directly below the line you are on — several
at once if you copied several files — and each one shows up as a numbered child
(`Image 1`, `Image 2`, …) of the document in the explore column. The bytes live
in the workspace — not the line — so they sync as a blob, not as text.

A picture whose bytes have not reached this device yet shows a placeholder
that names a known holder — *"Waiting for Studio to come online."* The message
wraps inside the image box. If Koru has not yet received trusted device or blob
origin information, it says it is waiting for a device with the image rather
than guessing a name. Open Koru on a device that has it and the picture fills
in by itself.

A paste can mix the two. Copy a Word document with paragraphs and inline
pictures and `Ctrl+V`: the paragraphs come in as text, and the pictures are
added as image blocks after them, in picture order. (Vector drawings from Word
do not come through — only photos and other raster pictures.)

Click a picture to select it: it wears a thin border with a box at each corner.
Drag any edge to resize — the top and bottom edges change the height, the left
and right the width — and drag a corner to change both. Hold `Shift` to keep the
aspect ratio; without it you can stretch the picture freely. A `W×H` label sits
over it while you drag.

The selected picture is a block. Drag its six-dot handle on the left, or drag
the picture itself, to move it above or below another block. Press `Enter` to
move into the following block; if the picture is last, Koru creates an empty
paragraph below it. Double-click the picture or its row in Explore to rename it;
unnamed pictures keep their generated `Image N` label.

A selected picture answers the alignment keys (`Ctrl+L`/`E`/`R`) the same
way prose does — left, centre or right within the column — and `Ctrl+C` copies
it to the clipboard as an image, ready to paste into another app. `Ctrl+X` does
the same then removes the picture from the page. Selecting several rows that
mix text and pictures copies them together: HTML Format carries every picture
inline, and a paste back into Koru restores the same order.

### Code blocks

Type `` ``` `` — three backticks — at the start of a line, then `Space` or
`Enter`, and the line becomes a code block: the fence text disappears and the
block renders in a mono font on a tinted panel, ready to type into. Name a
language straight after the backticks — `` ```rust `` then `Space` or
`Enter` — and the block keeps it; a pasted fence works the same way. The
fence waits for that last key so the language can be typed first.
`Ctrl+` `` ` `` toggles the focused line between a paragraph and a code
block, and `/code` converts without pinning a language.

Inside a code block, `Enter` starts a new line **in the same block** rather
than a new row — a code block is one block that holds many lines. To **leave**
the block, press `Ctrl+Enter` (move to the next paragraph, or make one), or
press `Enter` on the trailing
blank line (the "type your code, then `Enter` twice" idiom). Backspace at the
start of an interior line joins it with the line above.

Hover a code block and a small **language chip** appears at its corner —
`rust`, `python`, or `Auto` when none is set — with a **copy** icon to its
left. Click the icon to copy the block's source; a *Copied to Clipboard*
toast confirms it. Click the chip to pick a grammar (or `Auto` to clear it); the list ends
with **Mermaid**, which turns the block into a diagram — and turns a
diagram that was switched to a grammar back into one.
The dropdown opens with the chip's current value already
active, entries highlight as the pointer crosses them, and `Enter` confirms
the active one. Syntax color is derived from the text and the language;
it is never stored, so it follows the theme and never bloats a sync.

### Diagrams

AI chat replies also draw fenced `mermaid` blocks inline, in both chat tabs
and the side pane. While a reply is streaming, the code stays visible until
the fence closes. A diagram that is loading or cannot be drawn keeps its
readable source. **Copy as Markdown** and **Save as document** preserve the
original Mermaid text.

A code block whose language is **Mermaid** is a diagram: Koru draws it in
place of the text. Write a flowchart or a sequence diagram in
[Mermaid](https://mermaid.js.org) notation inside a fence that opens with
`` ```mermaid `` — or paste a Markdown document that holds one, or let an
agent write one over MCP — and the page shows the drawing, in the page's own
colors and font, in light and dark alike. The text is the truth and the
drawing is derived from it: it is never stored or synced, so every device
draws its own, and a page with a diagram opens as fast as one with a picture.

Koru draws **flowcharts** (`flowchart` or `graph`, every direction, groups
included), **sequence diagrams** (participants, actors, every arrow style,
notes, activations, and the `loop`, `alt`/`else` and `opt` frames) and
**pie charts** (`pie`, with its `title`, the percent on each slice and a
legend beside; `showData` puts the values in the legend). Every
other Mermaid kind keeps its text and says so beneath it: *Koru does not draw
this kind of diagram yet*. Styling and interaction lines in the text —
`%%{init}`, `classDef`, `style`, `click` — are kept exactly as written and
ignored for drawing; the theme decides how a diagram looks.

**Starting one.** Type `/diagram` — or `/mermaid` — or choose *Diagram*
from a row's `+`. The block arrives with a small three-box example already
drawn and its text open with the example selected: type or paste your own
over it, or press an arrow to keep it and edit. On an empty line the line
becomes the diagram; on a line with words, the words stay and the diagram
goes below them. Typing `` ```mermaid `` and `Enter` (or `Space`) on an empty
line starts an empty one.

**Editing.** Click a drawing to select it, like a picture; arrow onto it and
the *Edit text* control appears at its corner. Press `Enter` (or click the
control, or choose *Edit text* from the right-click menu) and the text opens
above the drawing, which follows every keystroke. When a line cannot be read,
the block says which one — *Line 7: this line could not be read* — and keeps
the last drawing that worked beneath, labelled as such, until the text draws
again. `Esc` closes the text, and so does the check at the block's corner,
left of the copy icon; `Ctrl+Enter` leaves to a paragraph below. A
block that does not draw shows its text with the reason under it, never a
stale drawing. A very large diagram shows its text with *Too large to draw:
N boxes* (or *N messages*) rather than slow the page. An empty block shows
*Describe a flowchart or a sequence diagram here*.

**Looking closer.** Rest the pointer on a drawing and a small bar appears
at the block's corner with four controls: a magnifier, *Copy image*, *Save
as…* and *Edit text*. Click the magnifier — or double-click the drawing, or choose *Open*
from the right-click menu — and the drawing opens in its own view over the
page, at its natural size when that fits and fitted to the window when it
does not. Zoom with the `−` and `+` at the bottom, `Ctrl`+wheel, `Ctrl+=`
and `Ctrl+-`, or a pinch; `Ctrl+0` returns to natural size and the fit
control shows the whole drawing again. A drawing larger than the window is
scrolled with the wheel — `Shift`+wheel sideways, `Alt`+wheel up and
down, whichever way the wheel turned — stepped with the arrow keys, or
dragged, and never hides under the toolbar. The view takes the whole
window, sidebar and all, so a large drawing is seen as large as the window
allows. The view's copy control puts a picture on the
clipboard and its save control saves one; `Esc`, the `×`, or a click
anywhere on the dimmed window closes it. A screen reader hears the
drawing's title (or *Diagram*), the zoom, and each control's name.

A rendered Mermaid diagram in an AI chat opens the same viewer with a single
click, in either a chat tab or the AI pane. Zoom, pan, copy, save and dismissal
work as above. A diagram that has not rendered keeps its readable source.

**Copying and saving.** Copy on a selected drawing copies the whole block;
it arrives as a diagram wherever it is pasted in Koru, and as a fenced
`mermaid` block in other applications. *Copy image* in the right-click
menu — or the copy control that appears on the drawing, or `Ctrl+C` in the
drawing's own view — puts a picture of the drawing on the clipboard
instead, at twice the screen size, ready to paste into a slide or a chat;
the control shows a check while it does, the way every copy in Koru does.
Right-click a drawing and choose *Save as…* — or press `Ctrl+Shift+X` on
it, or click the save control beside the copy one — to save the picture as **PNG**
(at twice the screen size) or **SVG**; both look like the drawing on screen
on any machine, and the SVG needs no font. On Windows the dialog offers the
two types; on macOS the extension you type decides (`.svg` for SVG,
anything else for PNG).

**Screen readers** hear a drawn diagram as a picture named with what it
shows: the title and description the text declares (`accTitle`, `accDescr`),
then *Diagram, flowchart, 10 boxes, 12 arrows* and every arrow as a sentence,
or *Diagram, sequence, 4 participants: …; 12 messages* and every message. A
block that does not draw is announced as *Diagram, not drawn:* with the
reason, and its text is read as usual.

Agents connected over MCP learn how to write a diagram and whether it drew
from the model document (`koru://docs/model`, section *Diagrams*): every
read of a Mermaid block carries a `diagram` status with the same reason a
person sees.

### Inline code

For a span of code inside a sentence, select the text and press `` ` `` (the
backtick key), or press `Ctrl+Shift+C` (the `</>` button on the selection
bubble). The span renders in the same mono font and tinted background as a code
block. Press either again on an all-code selection to clear it.

### Formatting: select some words

Nothing is on screen until you select something. **Select some text and a small
dark bar appears just above it**, carrying everything you might do to those
words:

```
┌───────────────────────────────────────────────┐
│ Text ⌄ │ B  I  U  S │ ▤ │ </> │ Link │ T⊘ │
└───────────────────────────────────────────┘
```

Left to right: what the line *is* (a dropdown of **Text** and the four heading
levels), then bold, italic, underline and strikethrough, highlight, inline code,
a link, clear formatting, and the three alignments. (A `⋯` used to end the bar
holding super- and subscript; it is off the bubble until those two commands
work.) Every button has a keyboard chord — hovering one tells you what it
is, and the menus list theirs beside each row. Press `Esc`, or click away, and
the bar goes.

**It waits for you to let go.** Selecting is a drag, and a bar that turned up
the instant you had one character — then moved, then flickered, then vanished as
the drag crossed into the next paragraph — was in the way of the thing you were
doing. It appears the moment you release.

**`Ctrl+.` summons it without selecting anything**, at the caret. That is the
only way to reach the `Text ⌄` dropdown and the three alignments from the
keyboard — neither acts on a *range*, so neither is reachable through the
selection that otherwise brings the bar up. The formatting buttons work too, and
they do there what `Ctrl+B` does at the same caret: arm the next thing you type.
It stays put while you type under it and goes when you press `Esc`, click
elsewhere, or move the caret to another line. Summoned over a document's name or
inside a code block, nothing appears — neither takes formatting.

There is no undo button: `Ctrl+Z` and `Ctrl+Shift+Z`.

### Adding a block: the `+` in the margin

Hover any line and two small marks appear in the left margin: a **`+`** and the
six-dot drag handle you already know.

```
 +⠿  The product replaces Google Docs → Slack → Trello.
```

Click the `+` for the same menu `/` opens — a heading, a picture, a code block,
a divider, a task list, a document reference. The new block lands **below** the line
you hovered; hold `Alt` and it lands above. Nothing is created until you pick
something, so pressing `Esc` leaves the page exactly as it was.

**The menu opens with a search box, and the caret is already in it**, so just
start typing to narrow it down: `div` for a divider, `head` for the headings,
`list` for the list styles. What you type goes into the box rather than into
your page, so backing out of it leaves nothing behind. The same box is there
when you type `/`. Arrow up and down through the entries and `Enter` takes the
highlighted one; the wheel scrolls the list without moving what is highlighted,
the way scrolling anything else does.

### The page's own settings

The **`…`** to the left of the document's name opens them:

```
PAGE SETTINGS
  ▭  Page             Ctrl+Shift+P  ✓
      Color                ● ○ ○ ○
  ▪  Narrow           Ctrl+Shift+N
  ▬  Full width       Ctrl+Shift+G
  ─────────────────────────────────
  Focus mode          (   ) Coming soon
```

It stays open while you try things — every row there is a setting whose result
you are looking at — so `Esc`, or a click outside, is what closes it. It also
stays where you opened it, even though switching the width moves the page
underneath.

**Page and pageless** — the three widths:

| | |
| --- | --- |
| **Page** | the document on a centred page (820px) over a grey canvas, the way Google Docs and Word show one |
| **Narrow** | no page, but the lines wrap at the same 820px measure, centred |
| **Full** | no page and no limit — lines fill the window. This is the default |

Click a row, press its chord, or press `F7` to cycle them. **Color** sets the
color of the **canvas** — the area around the page — not the page itself. It
sits under **Page** because it belongs to it, and is greyed out in the other two
where there is no canvas to tint. Click a circle to pick one, or the row itself
to step to the next; the first is **Auto** (it follows your light/dark theme,
and the rest are tuned to match it). The mode and page color are remembered per
document.

**Focus mode** is listed but not built yet, which is why it is greyed out.

The **default** mode for new documents is a global preference — set it on the
**welcome page** (the *Preferences* section). A document's own choice, made in
this menu, overrides it. **Apply to all** on the same page switches every open
document to the chosen layout and clears per-document overrides, so the rest
follow it too.

The footer says only what applies here: the three document typefaces, undo, and
whether you are sharing. Theme is chosen on the welcome page and is not listed.

**Prose does not nest; a task list does.** In prose every line starts at the left
margin and `Tab` types a tab rather than indenting the line under the one above
it. Inside a list — and on any task row — `Tab` nests and `Shift+Tab` brings it
back out, bounded by the document so a line can never escape it. `F4` hides
ticked rows wherever they are. Structure comes from **headings** instead, and a heading is a property of the
line rather than a place in a tree — so making one, and unmaking it, never moves
anything.

**…except inside a list.** A list item is the one place a document *does* nest:
`Tab` turns an item into a sub-item (so a numbered list can read `1, 2, 2.1`),
and `Shift+Tab` brings it back out **in place** — the row stays above whatever
was nested under it or listed after it at the same level. With several blocks
selected, both keys move the selected roots together and keep their order;
selected children travel with their parent rather than moving twice.
`Ctrl+Shift+↑` / `↓` reorders the same selection; a fully selected list stays
one block even when paragraphs beside it are selected too. The markers are drawn
for you and never typed — a `3.` is just "the third numbered item in a row",
which is why deleting the middle one renumbers the rest. `Shift+Tab` on any
outermost item removes its marker and leaves a paragraph in the same place;
items after it become a new list whose numbering starts at 1. Apply the same
list style to that paragraph or middle list to reconnect compatible lists on
both sides. `Backspace` at the start of a list row does the same outdent.
`Enter` on an empty item steps out one level the same way (repeated Enter walks
out to ordinary text); `Enter` on a non-empty item continues the list.

Three ways to make a heading, all the same thing underneath:

| | |
| --- | --- |
| the bubble | select some words, then the `Text ⌄` dropdown; the level you are in is ticked |
| a chord | `Ctrl+Alt+1` … `4`, and `Ctrl+Alt+0` for ordinary text |
| typing | `#` at the start of a line, then a space — `##` for a two, and so on |

The hashes disappear when the line becomes a heading: there is no markdown in a
document here, only the heading itself. If that is not what you wanted, `Ctrl+Z`
puts them back as ordinary text.

Five ways to start or re-style a list:

| | |
| --- | --- |
| the selection bubble | select text or blocks, then choose the bulleted-list or numbered-list icon |
| a chord | `Ctrl+Shift+8` for bullets; `Ctrl+Shift+7` for numbering; press the active style again for paragraphs |
| the `+` | in the margin of any line — bulleted, numbered, to-do, lettered or roman |
| typing `/` | the same menu, without reaching for the margin |
| typing | `-`, `*` or `+` then Space for bullets; `1.` then Space for numbering; `[]` then Space for checkboxes |

Typed markers work at the beginning of existing text as well as on an empty
line: placing the caret before `two` and typing `- ` turns that same `two` row
into a bullet. The marker disappears; the text is not replaced.

The `[]` disappears — the row is wrapped into a `ListBlock` container, and the
row becomes its first item. `/tasks` from the slash menu does the same. The menu
wraps when the caret is in prose and re-styles when it is already in a list.
`Tab` nests; `Shift+Tab` and `Enter` on an empty item outdent one level in place.

Typing `/` also offers headings — `/header2`, or just `/h` to see the four.

Three ways to make a quote:

| | |
| --- | --- |
| typing | `> ` at the start of an ordinary line |
| typing `/` | choose `/quote` from the block menu |
| paste | copy a rendered Markdown/HTML blockquote and paste normally |

The `>` is a gesture and disappears; the quote is stored as a semantic block
with an inset and a vertical rule. Enter continues a non-empty quote. Press
Enter on an empty quote to return to ordinary text. Copying a quote preserves
it as a blockquote for rich destinations and writes `> ` in plain text;
`Ctrl+Shift+V` deliberately drops the quote structure.

ChatGPT's browser copy uses semantic `<blockquote>` HTML. Koru reads that HTML,
ignores ChatGPT's changing CSS classes, and keeps consecutive quoted paragraphs
under one continuous rule. If a source supplies only plain text rather than an
HTML clipboard flavor, its `>` characters remain ordinary pasted text.

### Callouts

A callout is a tinted box with an icon — the shape a tip, a warning or an
aside takes. Three ways to make one:

| | |
| --- | --- |
| typing `/` | choose `/callout` from the block menu; the current line goes into a new box |
| a selection, then `Ctrl+Shift+6` | select several lines and press `Ctrl+Shift+6`, or choose **Callout** in the selection bubble's list menu; the lines go into one box, in order. The same key on a line inside a box takes the box away |
| paste | copy a rendered callout from a rich source and paste normally |

The box holds ordinary lines — paragraphs, headings, lists — and the icon
sits beside the first of them. Enter inside the box stays inside: the next
line is another line of the same box. Press Enter on an empty last line to
step out below it. Backspace at the start of the first line takes the box
away and leaves its lines in place as ordinary text. `Ctrl+Shift+↑` / `↓` on
the first line, or dragging its grip, moves the whole box.

Lists work inside a callout as anywhere else: type `- `, `1. ` or `[]` then
Space on a line inside the box. Bold, italic, links, pills and tags all work
inside it too.

Click the icon to change the look. The picker offers an emoji and one of the
same nine colors the rest of Koru uses; a callout without a chosen icon shows
💡. The keyboard does the same in one go: `/callout red ⚠️` makes the box with
that color and that icon.

Copying a callout preserves it as a box for rich destinations. Markdown export
writes it as a blockquote whose first line starts with the icon — `> 💡 First
line`, then `> ` before each further line — and Markdown import reads such a blockquote
back as a callout, so a file round-trips. A quote whose first line does not
start with an emoji stays a quote.

A document that holds a callout needs a Koru that knows the block: an older
Koru opens it read-only rather than showing the text without its box, the same
rule as for dividers and quotes.

### Tables

Create a table by typing `/table`, then type GFM pipe-table source and press
`Esc` to validate and show the grid. Ordinary paste does the same when
the clipboard advertises Markdown or contains a high-confidence pipe table:

```markdown
| App | Notes |
| --- | ---: |
| Koru | **Fast** and `local` |
```

The grid renders bold, italic, strikethrough, inline code and links inside
cells, and respects delimiter-row alignment. Click a cell and type to replace
its contents. `Tab` moves across cells, `Shift+Tab` moves back, and Enter moves
down; moving past the last cell adds a row. Right-click a cell for row/column
commands or **Edit Markdown**. `Ctrl+Enter` creates a fresh paragraph directly
below the table and puts the caret at its start.

Rest the pointer on a table to reveal two floating buttons at its top-right.
They use the standard tooltip timing: a 400 ms intentional-hover wait, a 100 ms
fade in and a 75 ms fade out. They overlay the table and reserve no empty row of
their own. The horizontal-arrow button toggles its width policy — outward
arrows offer Extended width and inward arrows offer Compact width — and the
code button opens its Markdown source. While editing source, the table button
validates it and returns to the grid. `Esc` does the same while source is open,
and the context menu shows that shortcut beside **Show table**. Row/column insertion and
deletion stay disabled until the grid is visible. Rendered tables have 4 px of
air above and below, so two adjacent table blocks remain separated by 8 px
without inflating either block's selection area. Plain `Enter` on a focused
rendered table creates a paragraph below it rather than splitting its Markdown.
**Compact** (the default) fits and wraps within the document measure.
**Extended** retains wider, content-driven columns and scrolls inside the table
with a horizontal wheel or `Shift`+wheel when they overflow. This setting syncs
with the document; control visibility and the current scroll position do not.

If the delimiter row or column count is invalid, Koru leaves every source byte
visible and shows a line-specific error. Fix the source and press `Esc`
or the table button again. Plain paste (`Ctrl+Shift+V`) deliberately does not
create a table.

Pressing a heading you are already on returns the line to ordinary text, so one
button is both there and back. A heading is a line like any other: it takes
pills, bold and a highlight, and `Enter` at the end of one starts a plain
paragraph underneath — while `Enter` in the *middle* of one gives you two
headings, which is what breaking a title in half means.

**A list block has a name.** It appears in the explore column (as "List N" until
you rename it), and clicking it there scrolls to it in the document. You can
also open a list as its own tab — the same way you open a document.

**A horizontal rule** breaks a document into sections. Two ways to drop one in,
both leaving the caret in a fresh empty line beneath it:

| | |
| --- | --- |
| typing | `---` on an otherwise-empty line |
| the menu | `/divider` (or `/d`) |

`--` mid-sentence is left alone — it is an em-dash waiting for its pair, not a
rule. A divider is a block like a picture: drag the handle to move it, `Enter`
to open a paragraph below it (`Shift+Enter` for one above), `Backspace` to
remove it. It carries no text. Copying one out of a document writes `---`, the
way a heading writes `## `.

**Click the empty space below the last line** and the caret lands at the end of
the document, ready to type — adding a line if the last one is already written
on, and reusing it if it is blank. The page behaves like a page.

Two tasks can reference the same document: type the same name and you get the
same document, not a second one with a matching title.

## Importing content

Import one or several Markdown files (`.md` or `.markdown`), TextBundle
packages (`.textbundle`), compressed TextPacks (`.textpack` or `.zip`),
Microsoft OneNote content (`.one`, `.onetoc2`, `.onepkg`, or a ZIP containing
OneNote files), a Notion Markdown & CSV export (`.zip`), local Evernote exports
(`.enex`), or Google Docs into the
workspace you have open. The format choices are available in three places:

- open a new tab (the `+` beside the tabs), then **Import…** at its bottom, and choose a format
  (Markdown, TextBundle, Microsoft OneNote, Evernote, Google Docs, or Notion);
- click the workspace name, then **Import content…**, and choose a format
  (or **Import…** under the open profile's workspaces in the **Manage** tab,
  which opens the same chooser);
- on the Welcome tab, under *Bring your documents in*, press the format's button.

You can also drag one or several supported files or packages from File Explorer
or Finder anywhere into the Koru window. A `.zip` is sniffed: OneNote packages
first, then Notion exports (filenames ending in a 32-character id), otherwise
TextPack.

Adding a file through a file picker (**Choose files…** on the Welcome tab,
**Add files** or **Import files…** in Files) or pasting copied files does the
same for another app's
export: an Evernote `.enex`, a OneNote file or package, a TextBundle or
TextPack, or a `.zip` that is a OneNote or Notion export is imported, not
stored as a file. A Markdown file and any other `.zip` added this way are kept
as files, because adding a file means keeping it. A file attached to a document
or a task is always kept as the file it is.

A single stored file, including each attachment inside an import, can be up to
2 GiB. The export being imported has no size limit of its own.

Imported notes become ordinary Koru documents in the current
workspace. For Markdown, the first H1 is used as the page title and is not
repeated in the body; without an H1, the filename is the title. Headings,
paragraphs, quotes, lists, tasks, code blocks, tables, dividers, links and
common inline formatting are converted to their Koru equivalents. Leading YAML
frontmatter is preserved as a YAML code block.

Import begins in the background. Its toast stays visible until the work ends or
you close it; closing the toast does not cancel the import. A measured operation
shows its current percentage from 0–100, while work whose total cannot be known
yet shows a continuously moving progress bar. The toast is replaced by the
success notice when the import finishes, even when a large OneNote package
takes a minute or more.

Relative image links are resolved beside the Markdown file and their image data
is copied into Koru. Remote or missing images remain as links so the reference
is not lost. A batch is best-effort: a file that cannot be read does not stop
the rest. Koru opens up to the first ten imported notes as tabs, selects the
first one, and leaves any additional notes in Explore. The completion toast
offers **View**.

A TextBundle contains one Markdown note, metadata and an `assets` folder. Koru
accepts TextBundle versions 1 and 2 when their content type is Markdown. It also
accepts the same package compressed as a TextPack, including archives with one
outer wrapper folder. The contained note follows the same Markdown conversion
rules, and its local assets are copied into Koru.

OneNote import is offline: Koru reads the export files directly and never asks
for a Microsoft account. Notebook, section-group, section, page, and subpage
hierarchy becomes nested pages. Rich text, lists, tables, images, and embedded
files are converted. Handwriting is represented by a visible placeholder, and
equation source is retained with a warning where the export parser cannot
produce a rendered equation.

Links between OneNote sections, pages, paragraphs, and other addressable blocks
in the same import become native Koru document links. Following a block link
opens its page, scrolls the block into view, and briefly highlights it. If the
target was not included in the import, or an exported identifier is ambiguous,
Koru keeps the original `onenote:` link clickable and lists it in the imported
**Import report** page. On a computer with OneNote installed, the operating system may
still be able to open that original link.

Google Docs import goes through Google, not through files: choosing
**Import… → Google Docs** opens your browser to Google's sign-in, which doubles
as the document picker — you select one or several documents and confirm.
Koru can see only the documents you pick — never your whole Drive — and each
one is exported as Markdown and imported with its headings, lists, tables,
links and embedded pictures, the same way a Markdown file would be. The
sign-in's refresh credential is stored in your computer's secure credential
store (Windows Credential Manager, macOS Keychain, or the Linux Secret
Service), not in a Koru file; short-lived access is kept only in memory. If
Koru is running without its Agent, import still works but the sign-in lasts for
that process only. Closing the picker without choosing simply cancels the import.
A build of Koru made from source without a Google sign-in registration shows
**Google Docs** dimmed, with *Not set up in this build* beside it;
[CONTRIBUTING.md](../../CONTRIBUTING.md) explains how to supply one.

Notion import is offline: export from Notion as **Markdown & CSV**, then choose
**Import… → Notion** (or drop the zip). Koru strips the long ids Notion appends
to filenames, restores the page hierarchy under one container named after the
export, turns relative page links into Koru document links, copies images and
other files in, and converts full-page databases into tables with the CSV kept
as an attached file.

Evernote import is offline: export one or more notebooks from Evernote as
`.enex`, then choose **Import… → Evernote** or drop the files into Koru. Each
source file becomes a container named after the file, with its notes nested
inside. A repeated import always creates a new container; if the name is already
used, Koru adds `(2)`, `(3)`, and so on. It does not silently merge with or
replace an earlier import.

V1 keeps headings, paragraphs, lists, quotes, code, common formatting, links,
simple tables, checklists, tags, images, PDFs and other attachments. Attachments
also appear in Files. A picture a note holds inside its own text, instead of
as an attachment, is imported as an image too, whatever its size. A drawing
(SVG) held that way is kept as an attached file. A website's small icon, which
web clips keep as an icon file, is converted so it shows as a picture. A
picture that is only a web address is not downloaded, because import never
goes online: its address is kept as a link where the picture was. A picture
that pointed somewhere Koru cannot reach leaves a line saying a picture was
not imported. Superscript and subscript are kept, and lists of terms and
their meanings keep each term in bold. Exact Evernote GUID links between selected notes become
Koru links; an ambiguous link stays an `evernote://` link and is reported.
Encrypted content is not decrypted: the rest of the note imports with an
**Imported encrypted content** placeholder. Modern Evernote Tasks keep their
visible text but do not become Koru tasks. Their completion status, due date,
reminder, recurrence, flag and assignee are not imported; **Import report** names each
affected note. Ordinary Evernote reminders do not become due dates, and merged
table cells are flattened while their text is kept.

A note Koru cannot import is left out on its own; every other note in the
export is still imported. **Import report** lists each affected note by its title,
the same title to search for in Evernote, with what went wrong for that note
underneath: one line per reason, whether the note was left out or was
imported with something missing. A reason met several times in one note is
one line with a count. An
export is refused as a whole only when the file around the notes is itself
unsafe to read.

When an import brings in nothing, Koru says so in a message that names the
file and says nothing was added to the workspace. If the cause is in Koru, the
message says how many notes it had read when it stopped, where it knows, and
offers **Send report…**: that opens **Send feedback** with the failure already
written in it and **Include recent application logs** ticked, so you can add a
few words and send. If the computer ran out of disk space, it offers **Try
Again** for the same files. **Details** shows the technical reason, and **Copy
error** copies it.

If Koru stays busy or slow, after a large import for example, turn on
**Settings → System → Diagnostics → Record performance** before you send a
report. While it is on, every part of Koru writes how much processor and
memory it uses to a log on your computer, about every fifteen seconds while
it is working. The log holds numbers and the names of Koru's own tasks, never
your notes, and it goes out with **Include recent application logs**. Leave it
on for a few minutes while the problem shows, send the report, then turn it
off.

A note Evernote marked deleted or inactive is created directly in the workspace
Trash, using Evernote's deletion time when it is valid. It never flashes in the
live library first. If the running Store is too old to create it that way, Koru
stops the selected job before writing anything and asks for an update/restart.

One malformed note is omitted without stopping its siblings. An ordinarily
truncated ENEX keeps notes that were already complete. A security rejection
(for example an internal entity declaration or an XML limit) discards that
whole source—documents, resource puts and tag changes—while another selected
file can still import. Malformed vendor application data attached to a resource
is ignored because it contributes neither note content nor attachment metadata;
the note and attachment still import. Warnings are collected in one **Import report**
page per affected source. Evernote's normal external
DOCTYPE declarations are accepted but inert; Koru never fetches them or any
other network resource during this import.

### Attachments and files in a page

Type `/attach` (or use the `+` menu's Attachment row) to pick one or several
files. Each becomes an attachment pill on the page and a row under Explore's
**Files** mode. You can also type `@` and search for a file already in the
workspace — or restrict the search with `file:` (files only) or `doc:` (pages
only). Clicking an image attachment pill opens Koru's image viewer; other
files open in the app the operating system associates with that type.
Right-click it for **Open in app**, **Reveal in
File Explorer** (switches Explore to Files and scrolls to the row), **Save
as…**, or **Remove** (deletes the pill from the page; the file stays in
Files). If a file is in the Trash, the pill shows the same trashed treatment
as a binned document; if the file is gone entirely, the pill draws a broken
mark and a strikethrough name.

The two icon buttons at the top of Explore switch between **Documents** and
**Files**. Embedded OneNote or Notion files appear in Files and as attachment
pills in their pages. File rows use the file's MIME type (and its extension for older
entries) to distinguish PDFs, Office documents, Markdown, media, archives and
source files at a glance. Files are listed newest first. Clicking selects a
file; it does not open or save it. **Double-click** opens an image in Koru's
image viewer. Other files open in the app the operating system associates
with that type — a shared web link opens in the browser.
`Ctrl+click` toggles individual files, `Shift+click` selects a range,
and a drag moves the whole selection just as it does in Documents. Following a
file from search or **Show in Files** selects it normally: clicking another
file replaces that selection, and `Ctrl+click` can clear it. Right-click a
selection and choose **Open in app** to open it, **Rename…** (`F2`) to change
the name, or **Save as…** to write
another copy. With several files selected, **Open in
app** opens every selected file and **Save as…** asks for one destination
folder, then writes every selected file into it. With one file selected,
**Save as…** keeps the ordinary file-name picker. **Add files** in an empty Files view
and the import icon in the Files heading accept one or several arbitrary files
through the same batch path as drag-and-drop. File bytes are copied into the
workspace, so moving or deleting the original does not break the attachment.
Opening an image search result opens the viewer directly, switches to Files,
and selects that image. The viewer offers zoom, pan, fit, **Save as** and
**Open in external app**. Escape closes it and leaves the file selected.
GIFs use the shared viewer's still preview. Opening several selected files
together continues to use their system applications.
On Windows, you can also copy files in Explorer and paste them into Koru.
Koru asks **Import the following files?** before importing anything. In an
open document, choose **Attach to document** to add attachment links at the
start of the document, or **Import as files only** to add them to Files.
In Welcome, choose **Import**. **Cancel** or Escape leaves everything unchanged.
The question previews up to three names and counts any additional files;
your answer applies to the whole copied selection. Chat and terminal paste
keep their own behavior.
If the workspace already has a live file with the same BLAKE3 content hash,
Koru keeps the existing row and reports that the file is already known instead
of adding a duplicate. In a page, type `/attach` to pick a file and insert an
attachment link at the current row.

**A file can carry one note** — an ordinary Koru document attached to it. The
note icon to the right of a file's name opens the note as a tab; the tab wears
the file's icon and the file's name, and renaming the file retitles the note.
The right-click menu offers **Add note** on a file that has none and **Open
note** on one that does, for a single file only — a multi-selection gets
neither. A note never appears as a row of its own in Documents or Files, but
it is indexed like any other page and turns up in search. Trashing the file
trashes the note with it.

**Files added on another device appear here before their contents do.** A file's
name, type and place in the workspace travel with everything else, while its
contents wait until somebody wants them — otherwise every device would download
every attachment anyone ever added. A file whose contents are not on this device
is drawn greyed with a download arrow instead of its usual file icon; **click it
once** and Koru fetches it from whichever of your linked devices has it. It then
behaves like any other file and stays available offline, including after a
restart. Files already on this device are unchanged: a plain click selects them,
double-click opens them, and Open in app, Rename… and Save as… stay on the
right-click menu.

If no linked device is reachable the download waits rather than failing, and
finishes when one comes back. Files above 32 MB cannot be transferred between
devices yet and say so.

A content import keeps a progress toast visible until it finishes. **Stop** at
the end of the progress bar requests cancellation at the importer's next safe
checkpoint; the toast reads **Canceling** for three seconds and then closes.
Closing the toast with **×** only hides progress and does not cancel the import.
For Evernote, an already-running Store write is allowed to finish; the current
uncommitted source and its temporary resource spools are then dropped. Notes
whose Store commits already completed remain valid.

### Sharing into Koru from another Mac app

On macOS, Koru appears in the **share sheet** — the Share button in Safari,
Preview, Photos, Finder's right-click menu, and anywhere else the system offers
one. Share a page, a link, some selected text, one image or several files, and
Koru comes to the front and adds them to the workspace you have open, the same
way dragging the files in would.

Two things worth knowing:

- **Sharing works whether or not Koru is already running.** What you shared is
  written to a staging folder first; Koru picks it up the moment it is in front
  of you. If it is not running, sharing starts it.
- **Nothing is lost if the import cannot happen yet** — no workspace open, or a
  transfer that failed. What you shared stays in the staging folder and is
  picked up the next time you come back to Koru.

If you install more than one Koru — a stable build and a beta, say — each one
gets its own row, labelled with its channel, so you can tell which will receive
what you share. Sharing into Koru is not available on Windows.

**And this row has not been seen yet.** It appears only in an installed,
signed build — a development copy never registers with the share sheet —
and nobody has installed one and shared to it end to end. Everything on
either side of the row is built and checked; the row itself is the
unproven step.

## Folders

**A folder holds pages, canvases, files and other folders.** Choose **+** in
the heading above the tree and pick **Folder**, type a name and press Enter. The folder is made inside the folder whose page is in
front, or at the top of the workspace when none is. **New folder** in the
tree's **…** menu and a right-click on the tree's empty space do the same.

Drag a row onto a folder to file it there. A folder takes anything; a page
takes pages only; nothing can be filed inside a file or a canvas. A drop that
would break that changes nothing.

A Bot, a Koru chat and an agent connected through MCP can tell you what
folders a workspace has, an empty one included, and which folder a page or a
file is in. They can put a new page in a folder. Making, renaming and moving
folders is done in Koru.

### A folder's page

**Clicking a folder opens its page and unfolds its row.** The page shows the
path down to the folder, its name, and what it holds:

- **Folders first, as a shelf of one-line tiles.** Each tile has the folder's
  mark in the color you gave it, its name, and how many things it holds.
- **Everything else as a card with a preview**: a page's first screen, a
  canvas in miniature, a picture, or a file's icon.

A page, a canvas or a folder opens on one click. A file is chosen by a click
and opened by a double-click, because it opens in another app. The arrow keys
move through the tiles and the cards as one grid and Enter opens the one the
keyboard is on. **Back** and **Forward** step through the folder pages you
came by. A right-click on a tile or a card opens the menu its row in the tree
opens; **Rename** from there puts the name field on the card. A right-click
on the page's empty space opens the folder's own menu, and on Home the menu
of the tree's empty space.

**Home** is the same page for the top of the workspace. It opens when the last
tab is closed, from the heading above the tree, which carries the workspace's
name, and from the Launcher's **Home**.

### As a list, and in another order

Two controls sit at the top right of a folder's page.

**The button turns the cards into a list, and back.** A list is one row an
item: its name, when it last changed and, in a folder on disk, its size. A
date reads as how long ago for a
month ("3 days ago") and as the day after that. The **…** at the end of a row
opens the menu a right-click opens. On a narrow page the list keeps the names
and drops the other columns.

**Sort** chooses the order:

| Order | What comes first |
| --- | --- |
| **Last opened** | What you opened most recently on this device. What you never opened here follows, most recently changed first. |
| **Last modified** | What changed most recently. A Koru folder counts as changed when anything inside it changed. |
| **Name** | A to Z. |
| **Manual** | The order you arranged in the tree. |
| **Size** | The largest file. Offered for a folder on disk, which has no Manual and no Last opened. |

Folders stay first in every order. Home opens by **Last opened**, a folder as
you arranged it, and a folder on disk by **Name**.

**Each folder remembers its own view and order, on this device.** Two tabs
showing the same folder change together. Another device, and anyone the
workspace is shared with, keeps its own. What you opened and when is kept on
this device too, and is never sent anywhere.

### Mentioning a folder

Type `@` and part of a folder's name to mention it in a page. The pill wears
the folder's mark in its color, and a click opens the folder's page. A folder
on disk can be mentioned once the tree or an open folder page has shown it.
Its pill saves the folder's name and nothing about where it is on disk, so on
another device, or after the folder is removed from the workspace, the pill
keeps the name, drawn dimmed, and says **Folder unavailable** when clicked.

### External folders: a folder on this computer's disk

On Windows, a workspace can show an existing folder beside its own pages.
Choose **+** → **External folder** and pick the folder; it is attached to the
workspace in front. Running `koru .` in a folder (with the full executable
path if Koru is not on PATH) or choosing **Open with Koru** on it in Explorer
attaches it too, and asks which workspace: an existing one, or a new one named
after the folder. A folder that is already attached opens its workspace, and a
folder inside one is shown in its place in the tree.

**These are the original files on this device.** Attaching a folder does not
import copies or sync its contents, and a Store backup does not include them.
The folder and what is inside it are rows of the same tree, after the
workspace's own rows; a blue folder mark says a row lives on disk. Koru
follows the folder's `.gitignore` rules and hides files and folders whose
names start with a dot. A linked folder is shown as a link and opens in its
app instead of being unfolded.

**A folder on disk opens the page a Koru folder opens.** A Markdown or text
file's card shows its first lines, a picture's card a thumbnail, and anything
else its icon. A file that is not on this device (a cloud-only file) is never
read for a card. A text file's card opens the file where the page stood, and
Back returns to the page.

In the tree, one click on a text file opens it in the tab in front, so walking
through a folder leaves one tab, not one per file. A tab with unsaved text is
kept and the next file opens beside it. A picture, a PDF or any other file is
selected by a click and opened in its own app by a double-click.

**The menu.** Right-click a row or a card, press **Shift+F10**, or use the row's
**…**. A right-click on a folder page's empty space opens the menu of the
folder the page shows:

- **Show in Explorer**, with the full path as its tooltip.
- **Rename** changes the name in the row. Koru refuses a name that is taken,
  including a change of letter case alone on a typical Windows volume; go
  through an unused name if you need that.
- **New file** and **New folder**. A new folder is made at once as "New
  folder" and its name is ready to type over.
- **Move to Recycle Bin**, for a file or a folder inside an attached folder. A
  file goes at once. A folder asks first and says that everything inside goes
  with it, including files Koru does not show; Cancel is the default. Nothing
  is deleted permanently: where an item cannot go to the Recycle Bin, Koru
  refuses and leaves it alone. Tabs showing what was removed close, except a
  tab with edits that are not saved.
- **MCP access**, for the attached folder itself: what Bots, Koru chats and
  agents connected through MCP may do in it. **Read**, where every folder
  starts, lets them list the folder, search it and read its files. **Read
  and write** also lets them create a file or a folder, save over a file,
  rename, and move to the Recycle Bin. The row shows the choice in force.
- **Remove from workspace**, for the attached folder itself. This leaves the
  folder and its files on disk. Koru asks about unsaved edits from that
  folder across open windows, then closes its file tabs and folder pages and
  forgets its recent files. Other attached folders stay in place.

These change the original files on disk. A folder deleted in Explorer while
Koru shows it simply leaves the tree, and a page showing it moves up to the
folder that held it.

**What a Bot or an agent can do in a folder.** A folder attached to a
workspace can be read by that workspace's Bots, by a Koru chat that may read
the workspace, and by agents connected through MCP. They change nothing in
it until you set its **MCP access** to **Read and write**, and you set that
for each folder on its own: nothing a Bot or an agent does can change it.
Then they work on the original files as the menu above does, within the same
limits. Nothing is deleted permanently. To save over a file they have to
have read it, and the save is refused when the file changed since, so an
edit you made in between is not written over. A folder that is not attached
to a workspace stays out of their reach. A Bot reaches the folders of the
workspace it works in, and a Koru chat those of the workspaces it may read.

**Editing a file.** UTF-8 text of up to 1 MiB and 20,000 lines opens for
editing. A Markdown file opens as a formatted page; saving it writes back only
the blocks you changed, so every untouched line keeps its exact bytes, its
line endings, its frontmatter and its link definitions. The file's **…** menu
has **Open as plain text** and **Open formatted** to switch between the page
and the raw text, which sit in the same column at the same size, and unsaved
edits come across. Any other text opens as plain text, keeping its line
endings and byte-order mark. Binary files, other encodings and larger files
offer **Open in default app**. A file's page takes pasted text; it cannot hold
a picture, so it does not offer images. A file with attributes Koru cannot
keep safely through a save, such as compression, encryption or a cloud
provider's special attributes, has to be saved from its own app or with
**Save a copy**. Editing a file never turns it into a Koru document.

**A file saves itself**, a second after your last edit. There is no Save. A
quiet label beside the **…** speaks only when there is something to say:
*Saving…*, *Updated from disk*, *Not saved, retrying…*, *Not saved*, *Changed
outside Koru*. When a save cannot go through, a banner across the top of the
file says why and offers the way out:

- **Changed outside Koru.** Saving pauses so nothing is overwritten. **Reload
  from disk** takes the disk's version; **Keep mine** writes your edits over
  it on purpose.
- **Save failed.** The first failure is retried once, quietly. The second
  shows the reason, with **Try again** and **Save a copy**.
- **No longer connected to its file.** The file is unavailable, its folder was
  removed, or a rename could not be confirmed. Your edits stay in the tab;
  **Save a copy**, and **Try again** or **Reopen file** where they can work.
- **Something went wrong with this file.** **Save a copy** and **Copy
  details**.

**Save a copy** never overwrites an existing file. A tab that could not save
to its own file goes on editing the copy.

**A save leaves nothing beside the file.** The one exception: if another
program changed the file's hidden streams while Koru was saving, the previous
version is kept beside it as `.koru-original-<id>.tmp` and the file says
where, so nothing that program wrote is lost. Koru hides these copies from
its tree and its search. An earlier build kept one after every save; those
are not removed for you and can be deleted.

Renaming keeps the text you are editing, and you can go on typing while a
rename finishes. If Koru cannot confirm the rename it keeps your text in the
tab with **Save a copy** and **Reload from disk**, and does not write to the
old name on its own. A folder's rename also reaches its files in search.

**Opening a file that no attached folder holds.** **Open with Koru** on a text
file opens a read-only preview with a banner offering what it can become:
**Convert to Koru doc** where Koru can import the format, **Add to folder** to
copy it into an attached folder and edit the copy, or **Import as file**. Any
other file asks **Import this file?**. A preview never writes and is not
reopened with the session.

**Search.** Workspace search shows a separate **Local files** group with where
each result sits inside its folder and whether its name or its contents
matched. It searches included file and folder names, plus already-local UTF-8
text up to 5 MiB a file; binary and larger files are found by name. Opening a
hit lands on the words and marks the file's row in the tree. Searching never
asks for a cloud-only file to be downloaded. Global search and filters that
only Koru's own documents have, such as tags or Trash, do not include this
group. Koru indexes a folder when it is opened and checks the folders in view
and the open files when you return to the window; **Refresh** rescans the
rest, and a message says when a scan is incomplete and results may be behind.
When another app changes a file, its old content matches are hidden until it
is read again; its name can still be found. Removing a folder from the workspace removes its results without
touching its files; the index is a disposable cache, separate from your
documents.

**Folders kept in a cloud provider's folder.** A supported Cloud Files folder
can be browsed when its contents are already available locally. If the folder
itself still needs downloading, make it available in Explorer or your
provider's app first; until then Koru can refuse to open what is inside.
Opening one cloud-only file can ask for its download. Restoring tabs and
checking on return never do.

File tabs, the pages of folders inside an attached folder and eight recent
files are remembered on this device. An attached folder that is disconnected
shows as unavailable; it is not treated as empty. A trashed workspace's
attached folder offers **Restore** or **Use elsewhere**; neither deletes
files.

An agent connected to this computer's Koru over MCP can read an attached
folder's files. It cannot change them.

## Moving a document to Trash

Deleting a document does not remove it. It goes to the **Trash**, and stays
there until you empty it — nothing clears it on a schedule, so a page you binned
last year is still there.

**Select first, then move.** Click selects one document. `Ctrl+click` toggles
individual documents; `Shift+click` selects the full tree range from the last
clicked document, including the visible children of both ends. Open the `…` or
right-click anywhere inside that selection. The menu offers **Move to…** first
(`Ctrl+M`), then **Export → Markdown** or **TextBundle**, then **Move to
trash** / **Move N nodes to trash** — multi-select moves, exports, or bins the
whole set.

**Move to…** opens a centred picker of every workspace in this profile. Each
workspace row shows the same colour and emoji tile as the switcher. Walk with
`↑` `↓`, expand with `→` (or the caret), collapse with `←`. **Enter** on a
workspace puts the document at the top of that library; **Enter** on a document
makes it the last sibling; **Shift+Enter** makes it a child. **Alt+Enter** does
the same and follows the document (switches workspace when needed). Typing
filters by title across **all** workspaces in the profile. An unopened
workspace's listing is fetched only when you expand it; opening the picker does
not preload every workspace. A cross-workspace transfer continues on a Store
worker so a large document or file set does not freeze the window. A toast
offers **Undo**. Moving to another workspace in the same profile is supported;
another profile is not. If nothing is selected to move, the toast says so.

Moving selected rows that contain images or files copies their bytes into the
destination workspace before the source is replaced with its trail link. Those
images and files remain available after switching workspaces or restarting
Koru. A reference made by an older build without that copy is repaired from
another local workspace in the same profile when the bytes are first requested.

**Export → Markdown** writes one document via a save dialog prefilled with the
title, or several into a folder picker (one `.md` each). The last folder you
exported to is remembered. When the export finishes, a toast offers **Show** —
it opens the file (or the folder, for a multi-export) in File Explorer / Finder.

A link to another Koru page exports as `[[koru://doc/…]]`, carrying its heading
when it has one, and importing that Markdown back into Koru turns it into a
page link again. A link Koru does not recognise stays as ordinary text rather
than failing the file.

**Export → TextBundle** writes a TextBundle v2 package containing
`info.json`, `text.markdown` and any local images under `assets/`. A single
document defaults to `.textbundle`; use a `.textpack` or `.zip` filename to
write the same package as a ZIP archive. A multi-document export writes one
`.textbundle` package per selected document into the chosen folder.

You can also drag any selected row to move the whole selection; you do not need
to keep `Ctrl` held for the drag itself. When two or more documents will move,
they collapse to one carried row showing the total, including documents inside
a selected parent. Selected children collapse into their selected parent first,
because the parent carries its whole subtree. Drop in the middle of another
document to make the selected roots its children, or below the tree to put them
at the Library root. The moved roots remain selected after the drop.

Drag the selection onto **Trash** at the foot of the sidebar to bin it. The row
lights up and says **Move N items to trash** while you hover there. The menu and
the drop use the same Trash path, including asking when there is a lot inside.
Moving several selected roots asks about each of them in turn, and saying no to
one cancels the rest. `Delete` and `Ctrl+Shift+Delete` are deliberately not
shortcuts for this action.

**A page with pages inside it takes them with it.** If there are more than three
of them you are asked first, and told how many:

> **Move 24 items to Trash?**
> "Q3 Launch" contains 23 nested items. They will be moved together and can be
> restored from Trash.

Child pages are organization in the library, not blocks in the parent page.
Their titles and contents appear only when you open those child pages; they are
not repeated at the end of the parent document.

Note the count is **pages**, not lines: a long document with no sub-pages goes
straight to the bin without stopping to ask.

**Enter cancels.** The red button is reached with `Tab` or with the pointer, on
purpose — a dialog that appears under your hands should not read the next key you
happen to press as "yes, delete all of that".

A message appears at the bottom afterwards saying what went, with **Undo** beside
it for a few seconds. Undo puts it straight back where it was.

## The Trash

At the foot of the sidebar there is a **Trash** row. It always opens, including
when the bin is empty. Click it to open the Trash, which lists what is in there,
where each thing came from, and when it went.

The table shows where each thing came from, when it went, and who put it there —
**You** when it was this window, and the other person's name when it was not.
(If nobody has set a name it says *Someone else*; Koru will not guess.)

Click selects one row in Trash. `Ctrl+click` toggles individual rows, and
`Shift+click` selects the full range from the last click. Hover a selected row
for **Restore**, or use its `…` for *Restore* and *Delete permanently*; either
action applies to the complete selection. An unselected row becomes the sole
selection before its controls act. The `…` beside the heading has one option:
**Empty Trash**. Permanent deletion asks once for the selected set and cannot be
undone. The `Delete` key is not a permanent-delete shortcut.

When permanently deleting selected items, Koru processes each item independently.
If some deletions fail, the error says whether other items were deleted;
successful deletions remain in effect. The message follows the interface language.

Deleted delegated runs appear in this same list. **Empty Trash** includes them
in the confirmation count and permanently deletes them through the same
confirmed action as the other rows.

Restore puts a document back where it came from. If it is a child of a document
that remains in Trash, Koru moves the restored child to the workspace root; it
does not restore the parent or report success while leaving the child hidden.
**Save a copy** follows the same rule, so the new copy is live rather than being
created beneath the trashed parent. If the original place no longer exists, the
document likewise returns at the top of the library.

> **What "Delete permanently" means.** Trashing a document does not make the file
> on disk any smaller: the page is still inside your workspace, just somewhere
> nothing shows it. Emptying the Trash is what actually removes it.

## Document history: comparing versions

Every document quietly keeps versions. One is captured after a couple of idle
minutes, another during long stretches of continuous editing, and **Save
version** pins one on demand — before a big rewrite, say.

`Ctrl+S` does the same with a name: a small prompt asks what to call the
snapshot, and the named version shows its name in the list in place of
*Saved*. If nothing has changed since the newest version, the same prompt
offers to **rename** that snapshot instead — saving an identical copy twice
would only clutter the list. Leaving the name empty saves unnamed (or, in a
rename, clears the name back to its reason).

Open the right-hand context panel's **History** section to see them, newest
first, each with why it exists (*Saved*, *While editing*, *After editing*, …)
and when. Click one version and the button reads **Compare with current** —
what has changed since. Click two and it reads **Compare selected** — the
difference between them. Either way the comparison opens as its own tab:

- An added block sits on a green tint; a removed one on red, struck through,
  at the place it used to be.
- An edited block shows its words: what left is struck in red, what arrived
  is highlighted in green.
- A block that merely moved or changed order says so in one line, with the
  start of its text, rather than repeating itself in full.
- Long unchanged stretches fold into "*n* unchanged blocks", keeping a few
  blocks of context around every change.

The diff always reads **older → newer**, whichever order you clicked, and the
header says which versions it spans. The comparison keeps the document's own
page layout — Page, Narrow or Full — so it reads at the same measure as the
page it is about. Comparing is only a question: it never
saves a version and never touches the document, and the tab is a working view
— it is not reopened after a restart. Restoring an old version is not in this
panel yet; it exists today through Koru's MCP tools.

## When somebody else deletes a page you have open

If you are sharing a workspace and somebody bins a document you have open, **your
tab stays open** and grows a strip across the foot of the page — at the bottom
rather than the top, so it does not shove the first line of your writing down the
screen every time a peer bins something:

> **Sam moved this document to Trash**
> It left the Library while you were editing. Your unsynced changes are still
> here — restore it to keep editing, or save your version as a separate
> document.
>    [ Restore ]  Save a copy  ×

You can carry on typing — nothing you write is lost either way. There are two
answers:

- **Restore** puts the document back where it was, and the other person is told
  that you did.
- **Save a copy** makes it *yours*: a new document, named `… (copy)`, that opens
  straight away. The original stays in the Trash, so nobody has to argue about
  whose decision wins.

The tab of a document that is in the Trash wears a small bin icon, so you can see
it without switching to that tab. The × dismisses the message for that document
only — another one being deleted will still tell you.

If nobody has set a name on their profile it just says *This document was moved
to Trash*, with no name attached. Koru will not guess: it would rather say
nothing than tell you the wrong person deleted your page.

## More than one window

A tab is a thing you opened; a **window is a whole workspace**. Most of the time
a tab is what you want; another window lets you keep two views on screen at once.

When two windows open the same workspace, both show the same work,
each keeps its own tabs, caret and scroll position, and typing in either shows up
in the other straight away — there is nothing to save or refresh.

Useful for keeping a reference list visible while you work further down, or for
having a document open beside the one that links it. Only the first window's
tabs and shape are the ones that come back next launch.

**A popped-out document is a window too.** Closing one asks what you want: close
it outright, or **restore it as a tab** back in the main window. Tick *remember
my choice* and Koru stops asking — it reuses your answer for every popped-out
window from then on (change it by editing `popout_close` in the settings file:
`ask`, `close`, or `restore`).

Closing a window closes that view and nothing else, whichever window it is —
close one and a document opened from it stays open, and Koru quits when the last
window goes. The size and position that come back next launch are the
first window's; once that one is closed they stop moving, rather than being
replaced by the shape of whatever document you happened to close last.

To open at a specific size instead of the remembered one:

```sh
koru.bat --window-size 1024x768       # ./koru.sh --window-size 1024x768
koru.bat run -- --window-size 1024x768
```

The size is the inner client area in logical pixels, at least 720x600. A
maximised last session is not restored.

## Working with someone else

Launch two instances, each with its own name:

```sh
koru.bat run -- --peer A       # ./koru.sh run -- --peer A
koru.bat run -- --peer B
```

They share one workspace — the same folder, which is what makes them the same
document. (`--peer` gives each its own name, its own window position and its own
update file; it does *not* give them separate content. Separate content is a
separate profile — `--profile <path>`.) Type in one and it shows up in the other within about a third of
a second. The status bar's right-hand slot tells you which peer you are and
whether you are sharing.

`F5` stops and starts sharing. This is worth trying deliberately:

1. Press `F5` in both windows so each reads `offline`.
2. Edit the *same task* in both — type at the start of the line in one and the
   end in the other, bold a word in one, indent it in the other.
3. Press `F5` in both again.

Everything survives. Both edits are in the line, both marks are applied, and the
task keeps the edit one window made while the other was moving it. There is no
"last save wins" and no conflict to resolve.

Close one window, keep working in the other, reopen it — it catches up. Nothing
needs to be running for your work to be safe.

After two people have edited the same line, `Ctrl+Z` takes back your own typing
and leaves theirs alone. The one rough edge left: if the other person deleted
the thing you were editing, `Ctrl+Z` does nothing at all — it declines rather
than bringing back something they removed.

## Installing Koru

**On Windows, use Setup or the portable zip.** Setup installs for your user
without administrator rights. The zip can be extracted wherever you like;
run **`koru.bat`** or `koru.exe` directly.

Setup offers **Add Koru to PATH and the right-click menu**, checked on the
first installation. It remembers the last choice for that channel on upgrades
and reinstalls; uninstall removes owned integration without changing that choice.
With integration enabled, open a new terminal and use `koru .`, or right-click
one folder (or its background) and choose **Open in Koru**. For an individual
file, choose **Open with Koru**. This does not change default file associations
or offer multiple-selection opening.

You can enable or disable it later in the Agent tray's **Links → Terminal and
right-click menus** section. The tray shows whether this installation is in PATH and
which installation owns the file and folder menus. Existing PATH entries keep their order,
so an earlier entry can still decide which `koru` a terminal runs. Enabling a
different installation changes the menu owner; disabling or uninstalling
one removes only the entries it still owns, preserving other channels and PATH
entries you added yourself. An isolated development `--root` cannot change this
integration. If cleanup cannot complete safely, uninstall keeps the installed
programs and reports the failure so you can resolve it and retry.

Before installing, upgrading or uninstalling, save your edits and close all Koru
windows, including other copies or channels. Setup checks this before stopping
background services, so an unsaved window keeps the service it needs to save.
If a process remains in the installation folder, Setup stops and preserves the
programs instead of forcing it to quit.

Inside the zip are six programs and everything they need: `koru.exe`, which is
the workspace window; `koru-agent.exe`, which owns the notification-area icon, global shortcuts,
networking, and updating — and also the public API and the Store worker that
writes your content, which it runs as workers of itself;
`koru-com-notification.exe`, the one-shot helper that catches a button press on
a reminder; `koru-mcp.exe`, which an AI host starts on demand;
`koru-voice-worker.exe`, the only program that ever opens your microphone; and
`koru-updater.exe`, which does the replacing when an
update is installed. Beside them are the fonts Koru draws with, the public MCP
contract, a `VERSION` file, a `README.txt` and `release-files.json`, which is
the list a download is checked against.

**You only ever start `koru.exe`.** It brings up the agent, which serves the
public API and its Store worker from further copies of itself, and it looks for
its neighbours **in its own folder** rather than anywhere else on your machine —
so a nightly copy can never end up running a stable one's service chain. If you
open Task Manager you will therefore see several `koru-agent.exe`: that is one
agent and its workers, not several agents. The six go together: they are
built, signed and released as one thing.

**Your content is not in that folder.** It lives under
`%LOCALAPPDATA%\Koru\<channel>\`, with `store\` (your workspaces, documents and
images) and `agent\` beside it. So the extracted folder can be moved, replaced
or deleted without touching a word you have written — which is also why an
update can replace all six programs and leave your work where it is. An
update from a build that still had the standalone Koru AI window
(`koru-ai-chat.exe`, retired on 2026-11-03) closes that window if it is open
and removes the program; your chats are not touched.

## Updates

**The agent does the updating, not the window.** It checks, it downloads, it
verifies, and it drives the swap; a Koru window's part is to show you what it
found and to pass back what you pressed. That is why updating still works when
the window you were shown it in has since been closed.

The window's **Updates** modal is hidden from the overflow menu for now; the
tray's **Check for updates** checks straight away. The modal says what this
build is:

- **Channel:** *Stable*, *Beta*, *Nightly* or *Internal* — a fact about the build
  you are running, not a control. Nightly adds *"Nightly builds may be unstable
  and update frequently."*
- **Current:** the version, the build number, when it was **released** and the
  commit it came from. A build somebody compiled themselves was never released:
  it says `built` and when the executable was produced, and `debug` or `release`
  where the commit would be. Either way the time is in your own time zone.
- **Automatic checks: On / Off** and **Check for updates** — both greyed when no
  agent is connected, because there is then nothing to do the checking.

Escape closes it, and so does clicking anywhere outside the panel.

A build somebody compiled themselves also says which branch it came from, beside
the name at the top: **Koru (dev)**. Two windows from two working trees are
otherwise identical on screen.

### Your coding agents' own updates

Koru also keeps an eye on the agent CLIs it launches for you — Claude Code,
Codex, Grok, GitHub Copilot, Kimi Code, OpenCode and Qwen Code. Twenty seconds
after the agent starts, and once a day after that, it asks each one that is
installed for its version and asks the tool's own channel what it offers.
Each one that is behind gets a card at the top right of the window: *"Codex
update available · v0.163.0 → v0.165.0"*, with **Dismiss**, **Update** and ✕.

**Update** runs the tool's own updater — `codex update`, `claude update`,
`grok update`, and `npm install` for the ones that are only an npm package.
The card shows the updater's last line and a moving bar while it runs, then
says *"Codex updated · v0.165.0"* and goes away by itself, or *"Codex update
failed"* with the updater's last words and **Try again**. **Dismiss** or ✕ on
an offer puts it away until a newer release exists.

Two things to know. The check only sees tools on the agent's own `PATH`, which
on a Mac started from the Dock can be shorter than your shell's. And a chat
that runs an agent in managed mode accepts only the versions Koru has checked
([Chatting with a local agent](#chatting-with-a-local-agent)); updating to the
newest release can leave that chat saying *Needs a supported version* until
the next Koru admits it, while the agent's terminal tab keeps working.

### You are asked twice

A download is something you can ignore; an install closes your windows. Agreeing
to the first has never meant agreeing to the second, so Koru asks separately, and
**the release notes come first both times**.

**When a build is found**, a banner appears at the foot of the window: *"Koru
0.4.0 · build 412 is available"* — the same name the tray's About row gives the
build — with the release notes' title and a short summary under it.

| | |
| --- | --- |
| **Download update** | downloads it, and does nothing else yet |
| **Later** | not this build. It is not offered again until a newer one arrives |
| **View all changes** | opens the full release notes in your browser |

While it downloads, the banner reads *"Downloading Koru"* with the percentage and
the megabytes so far, and a **Cancel** button — which stops the transfer without
declining the build, so it is still offered afterwards. Then *"Verifying
update"* — *"Checking the package signature and archive."*

**When it is ready**, the banner reads *"Koru 0.4.0 · build 412 is ready"* and,
under it, *"Koru will close and restart to install this."* The primary button
now says **Restart and install** — a different label, because it is a different
consent, over a build that is now on your disk and checked. You cannot skip a
step by any route; the agent refuses a request that arrives out of order rather
than trusting the banner it drew.

**Your click's fate is always on screen.** While a consent is on its way the
banner says *"Asking Koru's agent…"*; if the agent has not answered after ten
seconds the buttons come back beside *"Koru's agent did not answer. Try again,
or restart Koru."* — and a click that could not be sent at all says immediately
that the agent is not connected. The banner never silently re-arms.

Once the agent hears the consent, everything is quick: your windows close,
and the updater's own small progress window ("Updating Koru") stays on screen
through the swap — it is the one thing running while Koru's files are being
replaced — until Koru reopens by itself.

If Koru cannot replace its own installation — a read-only folder, or somewhere
your account may not write — the first button is **Download manually** instead
and opens the download page. If a step fails, the banner says so and offers
**Try again**.

### What installing actually does

The agent asks **every Koru window** to close. That is the ordinary close, so a
window with unsaved work asks you about it in the usual way — and **saying no
stops the update**. Nothing is replaced, nothing is lost, and the banner comes
back for when you are ready. Windows have half a minute to answer; a window that
never does aborts the update rather than being closed underneath you.

Then the gateway/Store worker is stopped, the updater replaces the six
programs, and the agent starts the new build and **reopens the windows it
closed**. If the new build does not come up healthy, the previous one is
restored and restarted.

**Installing needs about 620 MB free.** The updater stages the package, backs up
everything it is about to replace, and verifies before it moves anything, so it
wants room for several copies at once — package × 5, plus what is installed, plus
a margin. It checks first and refuses with a plain message rather than running
out of room half way through. Your documents are not in the folder being
replaced, so none of that space is your content.

### Channels, and changing one

**Stable**, **Beta** and **Nightly** are three separate builds of Koru.
**A build follows its own channel and never switches itself**, in either
direction — a nightly install stays on Nightly, a stable install stays on Stable,
and neither will silently downgrade you.

**To change channel, download that channel's build and extract it.**
*Download another channel* in the Updates modal opens the download page. There is
no channel switch inside Koru, because flipping one could only ever change which
feed was polled: everything else — where your content lives, which store and
agent this build talks to — is decided by the build itself. As the footnote under
the buttons puts it: *"Koru updates within its own channel. To switch, download
that build and extract it — every channel can be installed side by side."*

**Side by side is real.** Two channels share nothing on disk: stable's content is
under `%LOCALAPPDATA%\Koru\stable\` and nightly's under `…\nightly\`, and each
has its own store and its own agent. Hover the notification-area icon to see
which is which — the tooltip names the version and the channel.

If the channel you are on currently points at a build older than the one you are
running, Koru says so once: *"This Koru build is newer than the selected
channel"*. **OK**, `Esc` or `Enter` puts it away.

**One limitation, and it is a limitation rather than a design.** `Ctrl+Shift+K`
is registered with Windows machine-wide, so **only one Koru can hold it**. With
two channels running, whichever agent started first has it; the second falls back
to `Ctrl+Alt+Space`, then `Ctrl+Shift+O`. **Right-click each
agent's icon to see which chord it settled on** — the *Open Launcher* row names it, so
you do not have to work it out by pressing things. If a build could not get any
of them, that row says *Open Launcher (no global shortcut)* and `Ctrl+K` inside its
window is the way in. Registration happens once, when an agent
starts: quitting the one that holds `Ctrl+Shift+K` does not hand it over, so
restart the agent you want to have it. Everything else about both installations
works normally — their tray icons, their windows, their own content.

### Opening a Koru link from outside Koru

A `koru://` link opens a page — from a browser, a chat message, a note in
another app. Koru does not claim the link type by itself: right-click the agent
in the notification area and choose **Advanced → Register koru:// links**. The row
above it always says who has it now — this build, another build by name, or
nobody — because every channel installs side by side and only one of them can
answer. Switching it on in one build takes it from whichever had it, and the
other's menu will still say otherwise until you reopen it.

**Unregister koru:// links** appears only when *this* build is the one
registered; removing another program's registration is not Koru's to do. No
elevation is needed and nothing is claimed unless you ask.

## Profiles and workspaces

When a Google account has never been connected to Koru, sign-in asks whether to
create a separate Koru account. **Create new Koru account** confirms; **Cancel** ends
the pending creation. **Continue offline** keeps local content available. If you
leave the desktop choice this way, **Return to account choice** reopens it.
If you meant an existing account, cancel and sign in to it, then on desktop open the
avatar, **Manage profiles…**, and on the Profile's page choose **Add another
Google Account…**.
Returning accounts do not show the new-account choice. A matching verified email
can instead require a fresh sign-in to the existing account before connecting.

If the connection fails after a decision, Retry recovers that same decision.
An expired or interrupted sign-in may have already created the account; sign
in again to discover it. Quitting before sign-in is saved requires a new sign-in.
Local Profiles, workspaces and paired-device trust remain available throughout.

If a saved account connection is missing or no longer usable, **Sign in again**
reconnects it while your local content stays available. A temporary storage or
connection failure may first require Retry so Koru can finish checking an older
saved sign-in. A problem with another saved account does not interrupt an
account that has restored successfully.

A **profile** is you — personal, work, or school. A **workspace** is a place to
put things, and a profile has as many as you like. Both are held by the Koru
Store, not by a folder you chose — see
[Where your work is kept](#where-your-work-is-kept).

On Windows, a workspace can also show a folder that stays on this computer's
disk, beside its own pages: see
[External folders](#external-folders-a-folder-on-this-computers-disk).

**The top of the pane is two buttons onto one switcher.** Your avatar answers
for *who*; the workspace name beside it answers for *where*. The switcher has
two pages and opens over the library rather than pushing it down: the avatar
opens it on **Profiles**, the name on the open profile's **Workspaces**. Choose
a profile and its workspaces slide in from the right, under a back row that
names the profile; the back row (or `←`) slides out again. Choosing a profile
never switches by itself — you switch profile by choosing one of its
workspaces, which opens that workspace in this window. Pressing the other half
of the header slides to the other page; pressing the half whose page is showing,
`Esc`, or a click anywhere else closes it. `→` or `Enter` on a profile goes in.

On the **Workspaces** page, pointing at a workspace shows its **Manage**
control at the row's end; it opens the **Manage** tab on that workspace. From
the keyboard, `↓` and `↑` move between workspaces, `→` moves onto the lit
workspace's Manage control and again to its pin control; `←` moves back.
`Enter` or `Space` activates what is lit. A screen reader announces the gear
as *Manage workspace* and names the pin action or its refusal reason.

In a workspace window, click the **Profile tile** at the bottom of the rail,
or press **`Ctrl+Alt+P`**, to open the Profile menu. Right-click the Profile
tile (or any profile row in the Profile menu) for **Rename**, **Change Icon &
Color**, and **Settings**. The shortcut works with
the pane open or folded and leaves it as you set it. The rail shows a circular
profile avatar without a status badge. Its background matches the profile's
chosen color, or the default background shown in Settings. Each menu row shows its name, email
or *No sign-in*, and workspace count when known. The current profile has a
checkmark and a tinted background.

In **Change Icon & Color** for a profile or workspace, select **+** at the end
of the color row to pick a custom color. Drag in the picker, enter a hex value
or select a recent color. The tile previews the change. Choose **Done** to
return to the panel, then **Save** to keep it. **Escape** closes the picker
and restores the previous choice.

Choose another profile's name to switch this window to its usable workspace,
or its waiting/recovery screen. Choose its **Open profile in a new window**
icon to open a separate window while keeping this one unchanged. On the
keyboard, `→` selects that icon and `←` returns to the name; `Enter` or
`Space` activates it. The current profile's checkmark is not an action.

Below the scrolling profile list are **New profile**, **Koru Cloud** with
the current sync state and linked-device count, **Settings**, and **Help and
feedback**. These actions stay visible while the identities scroll. Settings
shows its registered shortcut. Help and Settings are reached here rather than
through separate buttons at the bottom of the rail.

Sync and Profile management live in **Settings**. Its navigation starts with
**Account**: Cloud where available, Devices, Profiles and Workspaces, followed by
**Preferences** and **Coding**. The Profiles page has profile buttons and a
**+** button at the top. Choose a profile to see its sync and workspace details
below; **+** opens the new-profile form. Selecting a profile button inspects it without switching
your open workspace.
**Workspaces**, directly below Profiles, opens the workspace catalog for the
profile being inspected. The Workspaces menu's settings button and
`Ctrl+Shift+O` open it for your current profile. It includes New workspace,
Import, the workspace menus, archived workspaces and trash.
Hover **Help and feedback** to open its submenu beside the Profile menu. You
can also click it or press `→` when it is selected. `Esc` or `←` returns to
the Profile menu; moving to another profile-menu row closes the submenu.
Help opens directly onto the release timeline. The
nightly row shows the date of its latest completed release-file upload, in
your date format, followed by the stable releases and their publication dates.
Release subtitles truncate to fit the menu. If a date is unavailable, it is omitted.
If GitHub's API is unavailable or rate limited, Help reads its public release
feed instead. In that fallback, nightly shows its latest release update date;
stable dates are omitted because the feed does not give publication dates.
If both sources fail, reopening Help retries the list.
The current version opens its GitHub release page in your browser; local builds open
the GitHub releases list. A build without bundled notes says
*Not shipped with this build*. An offered update appears above it with its
current stage and one available action: **Download**, **Download manually**,
**Restart**, or **Try again**. Downloading, verifying and installing show
progress without another action. Restart retains the existing separate install
consent and terminal-session warning.

Choosing **Later** in the update banner keeps the offer in Help and clears
that offer's dot. Opening Help clears the unread release-notes dot for this
window, while an active update offer still contributes its own dot. **View all
releases**, **Send feedback**, **Star us on GitHub** and
**Follow on X** are the remaining Help rows. The last three use feedback,
GitHub and X icons.

The release rows, **View all releases**, **Star us on GitHub** and **Follow on
X** open through `www.koru.do/go/...`, which counts which row was opened and
by which version, channel and operating system, then forwards to the release
page, `koru.do/releases`, GitHub or X. **Send feedback** is not counted. The
Help release list and the update check also go through `www.koru.do`: the
site counts the version, channel and operating system asking, and the app
marks its first check of the day so daily use can be counted without any
install id. The site then serves the same list or the same manifest. If the
site cannot be reached, the app asks the update server or GitHub directly, so
an update is never missed.

The account chooser —
**Accounts…** on Manage's **Koru Cloud** page — switches between held accounts; **Add Account** starts
sign-in or returns to an unfinished account choice. Switching keeps your open
Workspace and tabs, local content, and established device sync. It shows the
selected account's retained Profiles together with local-only Profiles and
reports how many other Profiles are hidden. With no account selected, retained
Profiles remain visible with their account attribution and work offline.
Android's Account screen follows the same selection and local inventory rules.
Signing out removes that account's credential; it does not sign out the others.

The tab lists visible local Profiles and, for the selected Profile, each connected
Google Account. When the device has more Profiles than fit, scroll inside the
left pane; its scrollbar appears only while the list overflows. Profiles remain
selectable and eligible empty Profiles remain removable when Koru cannot reach
the public API. **Unlink** removes only that Google Account's authorization for
the selected Profile; it stays connected to other Profiles and never deletes
local content. Removing the last Google Account asks whether to make the Profile
offline-only, then requires a fresh sign-in with that exact Google Account.
Koru changes the row only after the public API acknowledges it. The Profile,
its workspaces, established trusted-device sync, and offline access remain.
**Add Google Account** opens the system browser for a fresh Google sign-in.
Returning from Google does not connect anything yet: Koru shows the verified
email and asks whether to connect that exact account to the selected Profile.
**Connect Google Account** changes the row only after the account service
acknowledges the exact Profile authorization. **Cancel** abandons that candidate
on the service and changes no account, Profile, trusted device, workspace, or
content. If Connect and Cancel cross in flight, Koru reports the result the
service already committed rather than guessing locally.

If hosted account coordination says an old account was erased, the selected
local Profile remains usable offline. **Reconnect with Google** shows the
warning first, requires fresh Google authentication, and changes the local
`koru:` binding only after the server acknowledges the exact Profile. A live
identity mismatch is never overwritten and an email match never reconnects a
Profile.
**Delete profile and its workspaces...** asks once and moves the Profile and
its Workspaces to Trash together as one deletion, restorable for 30 days
under **Deleted profiles**; your other linked devices that sync the Profile
see the same deletion. **Remove from this device...** removes the Profile and
its settings from this device only — other devices keep it — and moves its
Workspaces, if it has any, to Trash for 30 days. Neither erases hosted
account metadata, so the hosted recovery listing can appear again after
sign-in. Removing the last local Profile returns to onboarding, where the
deletion can be restored.

A connected Profile separately offers **Delete from Koru...**. After a
Cancel-default confirmation and, when needed, a fresh Google sign-in, Koru
first removes the Profile from the hosted identity and then performs the same
recoverable local cascade. An unavailable service changes nothing and offers
retry or the distinct device-local removal. A device that learns later that a
local Profile was deleted elsewhere blocks that Profile behind three choices:
**Add it again** restores the same Profile to Koru from this device without
changing Workspace Trash; **Remove from this device** moves its active
Workspaces to Trash; and **Continue offline** retains the local Profile and
content but detaches it from the Koru identity so it cannot sync. Add it again
reactivates only this device. Other devices rejoin through normal enrollment.

**A removed Profile's AI chats go with it.** From the moment it is removed
they are hidden everywhere — chat lists, search across Profiles, and outside
apps connected through Koru's MCP server, which are told the chat does not
exist. For 30 days — the same time its Workspaces stay in Trash — they are
kept, and restoring the Profile brings its chats back at once. After that Koru
deletes every chat of that Profile from this device, with its attachments, the
next time it starts. Chats are never synced, so each device clears its own.

After Google sign-in, onboarding lists every Profile authorized for that Koru
identity and requires an explicit row selection even when there is only one.
If more authorized Profiles exist than fit, scroll inside that list; the action
buttons remain fixed below it and the scrollbar appears only while needed.
Each row says where its content can come from. A Profile retained on this device
offers **Restore on this device**; its Workspaces remain in Trash until restored
separately. A Profile held by another trusted device offers **Connect this
device** and waits for that device to approve and send content directly. A
Profile with no available copy remains visible and explains that another device
which still has it must sign in. Koru starts new-Profile creation automatically
only when the hosted identity genuinely has no Profiles.

If a Profile has no active Workspace, the Explore column offers **Create
workspace** first. Document creation commands lead to that same Workspace-name
prompt instead of trying to save into the local Welcome placeholder.

**`Ctrl+Alt+W`** opens a quick switcher, like the `/` menu: your workspaces
in a list under a search field, with the one you are in selected. Type to
narrow the list to the names that match, move with the arrow keys, and press
Enter to switch; Escape, or `Ctrl+Alt+W` again, closes it. It leaves the
Explore pane open or closed as you set it.

Click the **workspace name**, or the **…** under the workspace squares, and
you get the full workspace menu:

- every workspace in this profile, with the one you are in shown in bold.
  Clicking one switches to it; **Ctrl+click** opens it in its own window instead;
- a fixed **New workspace** bar, which asks for its name, then makes it and
  switches to it. Cancelling creates nothing;
- the bar's **`…`** menu, containing **Import content…** (with the same import
  formats as Explore) and **Manage workspaces…**, including its shortcut.

The panel is at most 300 px tall. A long workspace list scrolls between the
heading and that fixed command bar, so its creation and management actions do
not move out of reach.

`↑` and `↓` walk the list, `Enter` picks, `Esc` closes it and leaves the
keyboard where it was.

Workspace and Profile menus leave four pixels between rows, including fixed
workspace actions. Row highlights have vertical padding and equal side insets.
A divider separates the Workspaces heading from its list; the Profiles heading
has space below it. Workspaces stay in one list without a divider after pinned
entries or before the bottom actions.

Each row wears a small tile carrying that workspace's colour and emoji, so a
list of six is something you recognise rather than something you read. A
workspace that has neither still gets a tile, in the panel's own grey — the
names all start at the same place either way. Hovering a row also reveals a
pin or unpin button beside its `…` menu, so keeping a workspace at the top is a
single click.

**Right-click a workspace — or hover it and click the `…`** — for everything
else you can do to one:

| | |
| --- | --- |
| **Open**, **Open in New Window** | the same as clicking and Ctrl+clicking it |
| **Rename…** | edits the name in the row itself — `F2` over a row does the same. Enter saves, Esc cancels, and clicking away saves |
| **Change Icon & Color…** | pick an emoji from the same searchable, categorised picker as `/emoji`, including skin tones, and choose one of ten colours. With no emoji set, the tile shows the workspace's first letter |
| **Pin to Top** | keeps it at the top of the switcher |
| **Export Backup…** | writes the workspace, every document and every image to one import-compatible `.koru` file |
| **Archive Workspace** | takes it out of the switcher without deleting anything. If it is the current workspace, Koru opens a neighbour or returns to the welcome screen |
| **Delete Workspace…** | see below |

A name that is empty, or that another workspace already has, is refused **in the
field**: the box turns red, a line under it says why, and what you typed stays
there to fix. Nothing pops up over it.

Archiving or deleting the current workspace opens the next one, then the
previous one if there is no next row. Archiving or deleting the last active
workspace returns to the welcome screen.

**Deleting a workspace does not erase it immediately.** It moves to the
manager's **Deleted** section and can be restored for 30 days, with its archive
state, documents and images intact. If other windows have it open, Koru reports
how many and asks before disconnecting them. The Store alone purges expired
deleted workspaces. A deleted workspace's context menu offers **Restore
Workspace** in place of archive and delete.

### Managing workspaces

Under a profile's workspaces sit **New workspace** — made in the profile you are
looking at, which this window then switches to — **Import content…**, which
offers the import formats, and **Manage workspaces…**.

**`Ctrl+Shift+O`**, or *Manage workspaces…* at the foot of the switcher, opens
the **Manage** tab on a profile's page, at its **Workspaces** — the open
profile's for the shortcut, the profile the switcher was listing for the menu
row. There is one Manage tab: pressing either again brings it forward, and it
comes back after a restart like any other tab (a session saved by an older
version with a separate workspaces tab reopens on Manage too).

The section lists that profile's workspaces, pinned first, then in the
profile's own order, each with its color-and-icon tile and *Opened 3 hours ago*
under its name once it has been opened. The workspace this window has open is
tagged **Open**, and a pinned one **Pinned**. **New workspace** makes one in the
profile whose page you are on; **Import…** — only on the open profile's page —
imports content into the open workspace.

A click selects a row; a double-click, or Enter on it, opens it — switching to
its profile first when it belongs to another one. `F2` renames the selected
row in place. Each row's **•••**, or a right-click anywhere on it, opens the
workspace's menu: Open, Open in New Window, Rename…, Change Icon & Color…, Pin
to Top, **Move Up** and **Move Down** within the profile's order, **Move to
Profile ▸**, Copy ID, Export Backup…, and Archive, Unarchive, Delete or Restore.
A row that cannot be chosen is dimmed and says why when you point at it —
*Open* on the workspace you already have open, or *Open in New Window* on
another profile's workspace (*Switch to this profile first*).

**Show archived (n)** and **Show trash (n)** under the list open them in
place, with **Unarchive** and **Restore** on each row. Whether the archive is
open is remembered for the window; the trash is not. Deleted workspaces are
removed automatically, so the trash has no *Delete forever*. If an archive or
delete only partly finished, a line under the heading says so, with **Retry**
and **Dismiss**.

**Move to Profile ▸** hands the workspace to one of your other profiles.
Choosing one asks first, and names every terminal open in that workspace,
because they close before it moves — a session must not carry on under a
profile you did not start it from. Nothing else changes: the workspace keeps
its id, its documents and its history, and its projects follow it in Koru
Terminal. Moving it back is the same action with the other profile chosen.

Every Koru window on this computer can archive, delete and move workspaces,
however you opened it. If a row says *Koru could not confirm that this window
is part of this Koru installation*, the window is a Koru from a different
installation than the one running in the background — a second copy of the app,
or a build from another folder — or your system would not say which program the
window is; it holds no permission to archive, delete or move workspaces. Open
Koru from the installation you use and try again there. If it says its terminal
projects have not caught up, the workspace moved but Koru Terminal was not
answering at the time; choosing the same profile again repairs them.

The **Manage** tab lists every visible Profile, and each Profile's page the
Google, Apple, or email identities explicitly linked to it. Adding or unlinking an identity changes only
that explicit relationship; matching names or email addresses never connect two
Profiles automatically.

On the website, choosing a download starts Google sign-in if needed. A Google
identity new to Koru creates its account automatically. After signing in, you
return to the home page and the selected download starts; there is no additional
account question or success screen. The download buttons remain available if
your browser blocks the automatic download. An interrupted account request offers
Retry sign-in, which continues the same request.

A Profile's page offers two removals. **Delete profile and its
workspaces...** asks once and moves the Profile and every listed workspace to
Trash together as one deletion, restorable for 30 days under **Deleted
profiles** (see *Restoring a deleted Profile restores that deletion*, above).
Koru keeps the Profile record, its CRDT, deleted Workspace tombstones, and
Workspace databases. Your other linked devices that sync this Profile see the
same deletion and list it under their own **Deleted profiles**; a device that
keeps the Profile **Local only** is not told. **Remove from this device...**
hides the Profile on this device only — other devices keep it — and moves its
Workspaces, if it has any, to Trash for 30 days. The hosted recovery listing
is unchanged by either, so signing in may list the Profile again even when no
current device can supply content. Removing the
last visible Profile does not leave you on a profile-less Manage page. The
next launch enters the same **NeedsProfile** onboarding used by a new
installation, where you can restore a deleted profile, find unassigned
workspaces, continue offline or sign in before creating a new Profile and
Workspace.

**Show archived** and **Show trash** under a profile's workspaces in **Manage**
are independent. Trashed rows never appear in the ordinary workspace switcher;
press **Restore** on one to return it.

A workspace's name, emoji and colour follow the **folder**, not the computer:
they are written into `workspaces/<id>/workspace.conf` as well as into the
profile, so a workspace folder copied onto a stick and opened inside somebody
else's Koru arrives with its name and its colour rather than as an untitled
folder.

Click your **avatar** and you get every profile held by the Koru Store, with the
one you are in shown in bold and a `›` on each row saying it leads to that
profile's workspaces. A profile's emoji and colour are stored with the profile
and are also used by global search. The rows from *New profile* down remain
fixed at the bottom while a long list scrolls inside the panel, which is at most
420 px tall. The picker
does not scan profile folders or show paths from `profiles.conf`; Store profiles are personas, not folders.
Folder-only add, open and remove actions are therefore absent from this list.

Switching a workspace happens in the window you are in, and so does switching
to a workspace in another **profile**: the window changes profile to get there.

The first time you run Koru it makes a profile, an **Example** workspace and a
**Get started** document. That document is yours: change it, or delete it once
you have what you want from it.

**Holding Shift while Koru starts** asks which profile to open, rather than
reopening the last one. `--pick-profile` does the same without the key.
`--profiles` lists them all and exits.

Profiles can be renamed and assigned an emoji and colour from their row menu.
An unset emoji falls back to the profile's initials.

## Where your work is kept

**Koru does not ask you for a folder.** Everything you write — workspaces,
documents, the images you paste — is kept by the **Koru Store**, under
`%LOCALAPPDATA%\Koru\<channel>\store\`. The agent's own settings sit beside it in
`agent\`. *Advanced → Data folders* in the agent's menu opens either of them.

That is deliberately **not** the folder you extracted Koru into: an update
replaces every program in that folder and never touches this one.

To keep a copy of a workspace somewhere you choose — a backup drive, a cloud
folder — use **Export Backup…** on the workspace, which writes the workspace,
every document and every image to one `.koru` file that **Import…** takes back.

**When an update changes how the store is organized.** Some updates change the
shape of the store's own catalog — the first build that keeps your Profiles,
workspaces and Trash as a shared catalog your linked devices converge on is
one. The first launch of such a build migrates your catalog once, on this
computer and on each of your other devices as they update; it takes a moment
and keeps every Profile, workspace, reminder and Trash entry where it was. An
older build then refuses to open the migrated store rather than write into
something it does not understand. Before installing an update that says it
changes the store, keep a copy: `koru --backup` (below, under *If something
has gone wrong*) writes a whole-store backup you can go back to, and **Export
Backup…** keeps a single workspace. Restoring an older backup over the
migrated store loses whatever you did since it was taken.

To run a completely separate Koru against a folder of your own, start it with
`--root`:

```sh
koru.bat --root "D:\my koru"
```

That is a whole self-contained installation's worth of state — its own store and
its own agent — and it takes nothing machine-wide: no global shortcut, and it
will not update itself.

If Koru opens empty when it should not, check that the Koru Store is running and
that you are in the profile and workspace you expect (the explore pane's
switchers). Content lives in the store, not in a profile folder you once picked.

Document edits and task changes save continuously. A
[task/document mini app](TASK-DOCUMENT.md) has a separate **Save mini app**
action for its arrangement and linked choices; source content keeps saving
normally whether or not that arrangement is saved or pinned.

A text file opened from an
[external folder](#external-folders-a-folder-on-this-computers-disk) saves
itself too, a second after your last edit, and stays where it is on disk.

## Usage data

**Koru sends no usage data unless you turn it on, on each device.** Koru does
not ask: **Settings → System → Privacy → Share anonymous usage data** is off
until you switch it on. What it shares is which features are used, how well the
app runs, and basic facts about the computer such as its operating system and
screen size, much like what most websites collect when you visit them. It never
includes your documents, their names or anything you type. If you like Koru,
turning it on tells us what matters most to you.

Turning it off takes effect at once and deletes anything not yet sent. Nothing
recorded while it was off is ever sent, even after you turn it on. The choice belongs to this device: another computer of yours has
its own switch. The phone apps send no usage data.

## Koru in the app menu on Linux

The Linux download is a folder with nothing to install, so Koru adds itself to
your desktop's app list when you ask. **Add Koru to your app menu** on Welcome,
or **Settings → System → Show Koru in the app menu**, writes one launcher entry
for your user (in `~/.local/share/applications`), naming the `koru` you are
running and its icon. Koru appears in the app list at once, with its own icon
in the dock. No administrator rights are needed, and updates keep it working.

If you move Koru's folder, the entry points at the new place the next time you
start Koru from there. Turning the switch off removes the entry. The nightly
has its own entry, *Koru Nightly*, beside the stable one.

**Start Koru when you log in** works on Linux too: it adds an entry to
`~/.config/autostart`, which GNOME, KDE and most other desktops start at
sign-in. Koru starts in the background, without opening a window, as it does
on Windows and macOS.

## Document history

The context pane follows the active tab. If you switch to a tab like Metrics
while the pane is open, it says “No context for this tab.” Switch back to a
document or Bot to see its context again.

Open the context column with `Ctrl+J` and choose the clock icon. History follows
the active document. Koru saves versions automatically after two quiet minutes
and every ten minutes while editing continues; **Save version** adds a permanent
manual marker immediately.

`Ctrl+S` asks what to call one first. It opens a small panel with a single name
box: `Enter` saves the snapshot under that name, `Esc` cancels, and leaving the
box empty saves the same unnamed snapshot the **Save version** button takes. A
named snapshot shows its name in the History list where an unnamed one shows its
reason. `Ctrl+S` does nothing on the welcome screen, the Trash or the workspace
manager — there is no document there to snapshot.

**If the document has not changed since its last version, `Ctrl+S` offers to
rename that version instead.** The panel says *Rename snapshot*, the box opens
holding the name it has now — selected, so typing replaces it — and `Enter`
renames it. Emptying the box makes it unnamed again. Nothing is appended: a
second snapshot of state you already have a snapshot of would only make the list
longer. Koru asks the store whether anything has changed rather than guessing, so
the answer is right after a restart and counts an edit made on another device.
When Koru cannot ask — the store is not running — `Ctrl+S` saves, as before.

> Nothing about `Ctrl+S` writes your document: everything already saves
> continuously. A snapshot is a point you can come back to, not a save.

The visible History list refreshes immediately when opened or when the active
document changes, then every five seconds. Selected version IDs and comparison
status survive refreshed rows. Closing History or the context column stops its
refresh deadline and all History listing traffic.

Select two rows and choose **Compare selected**. Koru compares the typed document
states—including moved blocks, task state, metadata and formatting—not an
exported Markdown approximation. The work runs in the background, so opening
History or comparing a large document does not pause typing.

Rows explain why they exist: for example *While editing*, *After editing*,
*Before MCP edit*, or *Before restore*. MCP and restore operations keep paired
before/after points so their effect is inspectable. Restoring a saved version
creates a new change at the head of the document; it does not erase later
history, and other replicas converge on it normally.

History is included in `.koru` exports and whole-Store backups. There is no
automatic deletion in this release.

### If storage goes offline

Koru keeps your documents in the **Koru Store**, a worker inside the API Gateway
that is the only component allowed to write them. If the gateway stops or is
restarting, the word **Offline**
appears at the end of the tab strip, and in a popped-out document window it
appears in that window's own title bar.

**You can keep typing.** Click *Offline* and it tells you where your work is:
either *nothing is waiting to be saved*, or how many documents have changes that
are **saved on this computer** until the store is back. When it returns, they are
sent and the word goes away by itself.

The popover also shows the last connection error and whether Koru is retrying
automatically. A running gateway from another build or channel is not considered
this Koru instance's service; the error text distinguishes that mismatch from a
gateway that is simply absent.

If you close Koru while it says Offline, it asks first — and the question tells
you which of the two situations you are in. Work saved on this computer is safe
and closing costs nothing; if Koru could not save it anywhere, it says so and
names the reason before letting you close.

One thing does not work offline: **inserting an image**. Its bytes go straight to
the store, so `/image` is greyed out with the reason on the row until the store
is back.

### If something has gone wrong

**Your workspace is backed up automatically.** Every time Koru starts it copies
the document aside *before* writing anything, and again once an hour. The twenty
most recent copies are kept in the `backups/` folder inside your workspace. That
first copy of each session is the one that matters: it is your content exactly as
it was before this run touched it.

To take a copy right now, somewhere of your choosing:

```sh
koru --backup
koru --backup "E:\backups\koru"
```

Koru tells you when something is not routine, in a dialog before the window
opens:

- **It recovered from a backup.** The live document would not open. The dialog
  names the backup it used, and where it kept a copy of the unreadable file —
  which is copied, never moved. Check your recent work is there before typing
  more.
- **It is read-only.** The workspace was written by a *newer* version of Koru
  than the one you launched. Nothing will be saved this session; the status bar
  says `read-only` for as long as it lasts. Open it with the newer version.
- **A peer's file was skipped.** Someone else's update log would not read. Your
  own work is unaffected.

**An empty window means an empty workspace** — never a failure to load. Anything
that could have opened blank raises a dialog first, and Koru would rather refuse
to open than let you type all day into something it cannot save.

See [where your work is kept](#where-your-work-is-kept) for the storage layout.
Preserve the files named by a recovery message before attempting a manual repair.

## Cloud sync

Open the context column with `Ctrl+J` and choose the cloud icon. It says what
Koru Cloud holds of **the document in front of you** — only that document, and
it follows you as you switch documents:

- **This document** — *Synced* when Koru Cloud holds this document as it is
  now, *Not synced yet* when it does not (it has never gone up, or you have
  changed it since it last did). *Not checked against Koru Cloud yet* means
  nothing has measured it since Koru started, and *Off, or not signed in on
  this device* means this Profile does not sync here.
- **Local** — when it last changed here, and whether that change came from this
  device, from a named device of yours, or from Koru Cloud.
- **Images** — how many of the pictures in this document Koru Cloud holds,
  *7 of 7 synced*. If this device is still missing some of them, the same line
  says how many and which device has them; pictures travel after the document,
  so one can still be on its way.
- **Files** — the same for everything else the document holds: PDFs,
  archives, spreadsheets.

A file counts as synced once Koru Cloud holds all of it; one still going up is
not. A document with no pictures shows no Images line, and one with no other
files shows no Files line.

How the whole Workspace is doing — how many of its documents and files are on
Koru Cloud, what is moving, and what is waiting for another device — is on
Manage's **Koru Cloud** page, under the Profile's **Show sync progress**.

Everything in this section is the **desktop's** context column; a phone shows
none of it, and says why a picture has not arrived where the picture is.

**Copy details** puts those same lines on the clipboard as plain text, with the
exact times rather than the abbreviated ones the column shows, so they can be
pasted into a message. `Ctrl+Alt+K` does the same without the pointer.

The section refreshes when the document changes and every five seconds while it
is showing; closing it, or the column, stops that entirely. Nothing it shows is
kept on disk — after a restart it is blank until the next pass runs.

**One thing about disk space, said once.** The first time Koru reads a picture
after this upgrade it writes a second copy into its new shared store and leaves
the original exactly where it was, so an older Koru can still open the same
content. Nothing removes either copy yet, so a workspace full of pictures takes
roughly twice the space it did until that changes.

## Every key

### Writing

| | |
| --- | --- |
| `Enter` | split the line into a new task |
| `Enter` (in a code block) | new line in the same block |
| `Ctrl+Enter` (in a code block) | leave the block — next paragraph, or make one |
| `Ctrl+Enter` (in a paragraph) | create a paragraph below without splitting the current one |
| `Alt+Enter` | create a paragraph above without splitting the current block |
| `Enter` (on a rendered table block) | create a paragraph below the complete table |
| `Ctrl+Enter` (in a table) | create a paragraph below the complete table |
| `Ctrl+Shift+Enter` | tick or untick the box on this line — a task or a checklist item; nothing on a line with no box |
| `Esc` (in table source) | validate and return to the rendered table |
| `Backspace` at the start | join into the line above |
| `Backspace` at the start of the first list item | convert it to a paragraph |
| `Ctrl+Shift+7` / `Ctrl+Shift+8` | toggle only the selected rows between numbered / bulleted list and paragraphs |
| `Ctrl+←` / `Ctrl+→` | move by word |
| `Shift+←` / `Shift+→` | select by character |
| `Ctrl+Shift+←` / `Ctrl+Shift+→` | select by word |
| `Ctrl+Backspace` / `Ctrl+Delete` | delete by word — a pill counts as one |
| `Ctrl+A` | select the current block; press it again to select the document body (not its title) |
| `Ctrl+C` / `Ctrl+X` | copy / cut — the selection, or the whole task |
| `Ctrl+V` | paste |
| `Ctrl+Shift+V` | paste as plain text — drop headings, marks and pictures |
| `Home` / `End` | start / end of the line |
| `Page Up` / `Page Down` | move the caret a page, scrolling smoothly; `Shift` extends the selection |
| `Esc` | dismiss a picker, or drop the selection |
| `Ctrl+Shift+D` (hold) | dictate — see [Dictating](#dictating) |

Deleting or cutting the full document-body selection leaves a fresh first
paragraph ready for typing. The title remains unchanged.

### Formatting

| | |
| --- | --- |
| `Ctrl+B` / `Ctrl+I` / `Ctrl+U` | bold / italic / underline |
| `Ctrl+Shift+C`, or select + `` ` `` | inline code |
| `Ctrl+` `` ` `` | toggle a code block |
| `Ctrl+Shift+S` | strikethrough |
| `Ctrl+Shift+H` | cycle the highlight color |
| `Ctrl+L` / `Ctrl+E` / `Ctrl+R` | align left / centre / right — Word's keys |
| `Ctrl+Alt+1` … `4` | heading 1–4 (documents only) |
| `Ctrl+Alt+0` | back to ordinary text |
| ``Ctrl+\`` | clear formatting, colors included |
| `Ctrl+.` | show the formatting bar at the caret (documents only) |

### Pills

| | |
| --- | --- |
| `/` | command menu |
| `@` | document entity picker |
| `Ctrl+Shift+L` | link |
| click a date pill | re-open its picker |
| click a document pill | follow it in this tab |
| `Ctrl+click` a document pill | open in a background tab (reuse if already open) |
| `Shift+click` a document pill | open in a new window |
| right-click a document pill | Open / Open in new tab / Open in new window |
| `Alt+click` a document pill, `@` mention or Koru link | choose where: a split up, right, down or left, or a new tab |
| click a `koru://` link | follow it inside Koru, like a document pill |
| click a link pill | open it in the browser |
| `Ctrl+click` a link | open the URL without leaving Koru |
| hover a link | URL chip with copy and edit |
| click an attribute chip | open that attribute's picker for that block |
| click the `×` on any chip | take that one tag off, or clear that attribute (hover the chip to see it) — a dashed due chip has none, being a task with no date to clear |

### Structure

| | |
| --- | --- |
| `Tab` / `Shift+Tab` | indent / outdent |
| `Shift+Enter` | on a selected block (a divider, a picture), open a paragraph above it |
| `Ctrl+Shift+↑` / `↓` | move the task, or the selected block, up or down |
| `Shift+↑` / `Shift+↓` | select whole tasks |
| drag across rows | select whole tasks |
| `Ctrl+D`, `Delete`, `Backspace` | delete the task or selection; nested tasks outdent one level |
| drag the grip | move a task, re-parenting on drop |

### Everything else

| | |
| --- | --- |
| `Ctrl+K` / `Ctrl+Shift+F` | search, or start something, over the page you are on |
| `Alt+D` / `C` / `T` / `B` / `S` / `A` | in the Launcher: a new document, chat, task, Bot, shell or agent terminal |
| `Alt+F` | in the Launcher: save the picture or files you pasted to workspace files |
| `Ctrl+F` | find text in the current document |
| `Ctrl+H` | open local search with Replace expanded |
| `Ctrl+Alt+F` | alternate Replace shortcut when the keyboard layout delivers it |
| `Up` / `Down` (in local search) | previous / next match |
| `Enter` (in local replacement) | replace the active match and advance |
| `Ctrl+Enter` (in local search) | replace all current matches |
| `Ctrl+Shift+K` | open the Launcher from anywhere on the machine (literal Ctrl on macOS too) |
| click the tray icon (Windows) | bring back the window you used last — or open global search when none is open |
| `Alt+↑` / `Alt+↓` (in Koru AI) | previous / next authored question; past the newest question returns to the composer |
| `Ctrl+Enter` (in search) | open the selected search result in a new window |
| `Ctrl+Shift+Enter` | tick or untick this line's box — a task or a checklist item |
| `Ctrl+Enter` | tick a task line; in a paragraph, table or code block it means what the Writing table says |
| `Ctrl+D` | delete the line; nested lines outdent |
| `Ctrl+Z` / `Ctrl+Shift+Z` | undo / redo |
| `F4` | show / hide completed |
| `F5` | sharing on / off |
| `F6` | move focus into the window's chrome — a standing reminder-recovery pill first, then the caption bell; `Esc` leaves it |
| `F7` | document only — page layout: Page → Narrow → Full |
| `Ctrl+Shift+P` `N` `G` | document only — Page, Narrow, Full width |
| `Ctrl+Shift+W` | close the other tabs and keep the one you are on. Shown beside *Close Other Tabs* in a tab's menu |
| `Ctrl+N` | a new window, on a new tab |
| `Alt+←` / `Alt+→` (macOS: `⌘[` / `⌘]`) | back / forward through the places you have been (or the mouse's thumb buttons) |
| click a document pill | follow it in this tab |
| `Ctrl+click` a document pill | open in a background tab |
| `Shift+click` a document pill | open in a new window |
| `Alt+click` a document pill, `@` mention or Koru link | choose where: a split up, right, down or left, or a new tab |
| right-click a document pill | Open / Open in new tab / Open in new window |
| `→` onto a document pill, then `Enter` | open it — `Ctrl+Enter` in a background tab, `Shift+Enter` in a new window |
| drag a tab up / down | pop it out into its own window |
| drag a tab to a view's edge | split the window: the tab gets a new pane there |
| drag a tab onto another Koru window | move it there — an edge splits that window, the strip places it |
| drag a library row into a pane | open it there — an edge splits, the strip places it, the middle opens a tab |
| drag the hairline between panes | resize them (panes keep at least 400 × 200) |
| click below the last line | caret to the end of it |
| `Ctrl+Alt+A` | pin **this** window above other windows (or click 📌 in its caption) |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | zoom in / out / reset (or `Ctrl` + scroll) |

### Tabs and columns

Open tabs belong to the window and can remain selected while Explore shows a
different workspace. Images follow the selected tab: Koru reads, stores and
copies their bytes through that document's home workspace, including after a
restart.

| | |
| --- | --- |
| `Ctrl+T` | new tab: search, start something, or go back to something recent |
| `Ctrl+Shift+A` | **Assign to Bot** — open the Bot assignment picker for the current paragraph, selection, document title, or selected task |
| `F2` | rename the row you are pointing at, or the document showing |
| `Ctrl+click` a sidebar row | toggle one document in the selection |
| `Shift+click` a sidebar row | select the full range, including child rows |
| `Alt+click` a document or chat row | choose where it opens: a split up, right, down or left, or a new tab |
| `Alt+click` a tasks queue, list or task | the same: a split up, right, down or left, or a new tab |
| row `…` / right-click | **Open in new tab**, **Open in new window**, **Export → Markdown** or **TextBundle**, or move the selection to Trash |
| `↑` `↓` `←` `→` | walk the explore tree, once it has the keyboard |
| `Enter` | open the row the keyboard is on |
| `Ctrl+W` | close this tab — or the window, when it *is* one document |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | next tab / previous tab |
| `Ctrl+1` … `Ctrl+9` | the workspace in that position down the rail |
| drag a tab | reorder it |
| right-click a tab → Move to New Window | move it into its own window |
| the two arrows in `LIBRARY` | fold / unfold the whole tree |
| `Ctrl+Alt+W` | the quick workspace switcher: type to filter, Enter to switch (without changing the Explore pane) |
| `Ctrl+Alt+P` | the profile switcher (without changing the Explore pane) |
| `Ctrl+Shift+E` | show / hide the pane (the logo does the same) — VS Code's Explorer key |
| `Ctrl+J` | show / hide the Context column |
| `Ctrl+Alt+J` | step the Context column to its next section (opens it first) |
| `Ctrl+Alt+K` | copy the Cloud sync section's facts to the clipboard |
| `Alt+1` … `Alt+8` | the views down the Explore column's rail, by place (top is `Alt+1`) |
| `Ctrl+Shift+J` | show / hide Koru AI in the right-hand pane slot (it replaces Context) |

## Bot conversations

To create a Bot, choose **Bots** in the sidebar and press **+** beside
the heading, choose **Bot** on a new tab,
or choose **New bot** in the **Assign to Bot** picker. Enter a name, choose an avatar,
and pick its agent/runtime from the pills below **This device**. The selected
runtime's readiness appears beneath the choices. If the chosen runtime needs
sign-in, choose **Sign in to …** directly from the dialog (signing in through
your browser for Claude, Codex, Grok, and Antigravity, or in a tracked Koru
terminal tab for interactive CLIs such as OpenCode and Kimi); if the runtime is
out of date or has a CLI update available, choose **Update** to run the same
updater used in **Settings → Agent providers** (or its tracked terminal update
command). **Manage agent providers**
opens agent configuration and keeps your draft so you can
return to it. **More** contains working-folder options. The runtime choice is
fixed after creation.

New Bots start with **Full access** when their agent offers it. This lets
the agent act without asking and can use account credits. To review actions
first, change **Permission** in the Bot's settings. An explicit choice when
creating a Bot takes precedence. Existing local conversations keep their mode.

The Bots list updates across open windows. If Koru loses contact with your
Bots, the last list for this workspace dims while Koru retries. Switching
workspaces clears those rows. If the window loses access, Koru clears the
list and tells you why. If a message asks you to restart Koru to see waiting
work, you can still open ordinary Bot conversations.

Open Bot tabs show their colored avatars in the open-tabs switcher as well as
the tab strip. When you reopen Koru, each main chat keeps its Bot's name
and each named thread keeps its own title, even before you select the tab.

#### Find a Bot or Room

Choose **Bots** in the sidebar. Use **All**, **Bots**
or **Rooms**. Start typing with the list focused or choose **… → Search chats**
to search by name. Press **Enter** to open the first match. Press **Esc**
or select **×** inside the search field to clear and close it. The **+** menu
offers **New bot** and **New room**.

Below **Inbox**, Bots and Rooms share one list with the latest activity
first. A message in a Room moves the Room up without moving each member's
direct chat. To keep a conversation at the top, open its **…** menu or
right-click the row and choose **Pin**. Drag pinned rows into place or
choose **Move up** or **Move down** from the same menu. Koru remembers
the order for this workspace on this device. **Unpin** returns a row to
its place by activity.

In a Room, only a new
Bot reply counts as unread. Reading a conversation leaves its cards waiting
in **Inbox**.

Select a Bot to open its main chat. Its preview stays visible when selected.
Double-click the Bot or hover over its row and select the chevron
to show or hide up to three recent threads. The sidebar lists the main
chat separately on the Bot row. The thread count excludes it.
Opening another Bot folds the first list.
Select a Room in **Bots** to open its conversation in a tab. Selecting it
again returns to that tab. If no Bot remains, the Room history fills the
chat area. Its faces stay in the same order when
the lead changes. To search within a conversation, choose **Find in chat**
from the conversation menu or press `Ctrl+F` (`Cmd+F` on Mac).

In a Room tab in the main window, select the Room name and choose
**Room details**. The right panel lists the members and marks the lead.
You can also toggle the panel with `Ctrl+J` (`Cmd+J` on Mac).
Right-click a member or hover over their row and open **…**. Choose **Make leader** to hand over the
Room. To remove a member, choose **Remove from Room…** and confirm.
Choose a new leader before removing the current one. Previous messages
stay in the Room, and the Bot stays available outside it.

Select a Bot to see its **Activity**, **Routines** and **Artifacts**.
Switch Bots using the faces across the top. If the row runs out of space,
select **+** followed by a number to see the remaining names. The Bot
you choose takes the last visible spot. Select **Room** to return to
the member list.

Switching the panel keeps your draft and the conversation in place.
Use `@` in the message to choose who answers.

#### Find a thread

Select the Bot’s name in the chat header to start a **New thread** or
switch to **Main chat** or one of up to three recent threads. The current
thread stays in that list with a check mark. A speech bubble marks a chat,
and circular arrows mark a routine conversation. Selecting either opens
the conversation. Hover over a routine and choose the pencil to edit it,
or highlight it with the keyboard and press Right Arrow. When there are more threads,
choose **Browse all** to search the full list. **Bot details** opens the
same panel you see when you select a Room member. In a Bot chat,
**Activity** shows the recent threads from the sidebar, current work
and upcoming routines. Select a thread or Room to open it. Open **Routines**
or **Artifacts** to see the full list. If there are more than three routines,
use **Search routines** to filter them by name.

In the Windows cloud preview, **Profile** shows the start of the Bot’s
instructions. Choose **Edit instructions** to open the full Role page.
Instructions created during Bot setup are available here. If you chose an
existing document for the Bot’s instructions, it also stays in **Documents**.
Under **Setup**, select **Model**, **Knowledge** or **Access** to open the
corresponding settings. **Memory** opens the linked page or takes you to
Library settings to set one up. **Location** shows where the Bot runs.

Each new thread starts with its own conversation history. In the Windows
cloud preview, a new thread asks for approval before using tools that
require permission, even if Main chat has Full access. If the Bot needs
a cloud update to support separate threads, you can keep using **Main chat**.

Hover over a Bot and use the chevron to expand its recent threads.
The icons match the ones in the full list. Open **…** or right-click the Bot
and choose **New thread** to start a conversation. You can also use the
**+** menu in the composer.

Choose **View all threads** in the Bot’s menu or **Show all** under its recent threads to
browse by date. Type part of a title,
then choose **All**, **Assigned** or **Routines**. Each row’s icon identifies
the kind of thread. Right-click a row or use its **…** to see its actions.
A shared Room appears under each participating Bot. Opening it from a Bot’s
list shows the conversation in the center and keeps that Bot’s list in place.
The header shows the Bot’s name, **+** for a
new thread and **…** for Bot settings. Use the back arrow or Escape to go back.

The **…** menu in Bot details also opens **Settings** for that Bot.
To investigate a problem, choose **Download diagnostics** in the Bot’s menu.
Choose where to save the JSON file. It includes the app version, platform,
provider, Bot status and, when available, timing and failure information
for up to 100 recent turns. It distinguishes Rooms from direct chats.
The report excludes message text, titles, credentials and raw cloud logs.
The suggested filename starts with the Bot’s name. After saving, choose
**Open file** to review the report, or **Reveal in Explorer** on Windows,
**Reveal in Finder** on Mac, or **Show in folder** on Linux to locate it.

Select a thread to open it here. Choose **…** or right-click the row to open
a menu beside it. The menu also lets you open a Bot
conversation in a tab, rename it or move an additional conversation to
Trash. In the separate Bots window, opening in a tab brings the main
window forward. For an assignment, choose **Open origin** or select the
page name beside the Bot’s name to return to the line you assigned.

The line under **Inbox** shows how many cards need you and how many
threads are running. When both counts are zero, it says **All done**.
Open **Inbox** to find conversations across Bots. **Needs me** holds
waiting cards. **In progress** shows active work. **All threads** lists
the remaining conversations. One search filters all three sections by
Bot name or title. A Room appears once here. A new message moves a
thread up. Opening it or changing its name leaves it in place.

With an older service you can still open the Bot’s conversations in
their usual order under **Activity** in the side pane. The workspace
queue shows only waiting cards.

#### Keep Bots in its own window

Right-click **Bots** on the sidebar rail or open **…** beside **Bots**.
Choose **Open as standalone app**. **Bots** stays on the workspace rail
with the same keyboard shortcut. To return to the workspace and close the
standalone window, choose **Bots** → **…** → **Dock to rail**.
Koru remembers the standalone window’s size independently of the main window.

Press **Ctrl+K** (**Command+K** on Mac) in the standalone window or choose
**… → Search Bots and chats**. The picker shows Bots and recent chats in
this workspace. Type a Bot name or chat title to narrow the results. A
Bot name also finds its routine threads and Rooms it belongs to. Use the
arrow keys and **Enter**, or click a result. A Bot opens its main chat.
A chat opens that exact conversation. Press **Esc** or click outside to
return to your draft.

Choose **+** → **New bot** to create a Bot directly in the standalone
window. Its chat opens there when creation finishes. **Manage agent
providers** opens Settings in the workspace. Return to **+** → **New bot**
in the standalone window to resume your draft.

In the Windows cloud preview, **New bot** from standalone or floating
Chats opens the workspace dialog. Choose **This device** or **Cloud**
there. Your current chat stays open.

When a Bot asks a question, the chat shows your answer above the reply that
follows it.

In a Bot conversation, select the panel icon beside the window controls
to show or hide the context pane for routines and artifacts.
When you switch Bots, the pane stays open on the same tab and shows
the newly selected Bot’s information.
Drag the divider beside the Bots list to adjust its width. Drag toward
the edge to collapse the list to avatars, or double-click the divider to
switch between avatars and the default list. Select an avatar or Inbox
to open it beside the rail. Choosing **Browse all** from a Bot’s thread
picker expands the list.
When the details panel sits beside the conversation, drag its inner edge
to resize it. Double-click that divider to reset the details width. These
widths last until you close the window.

On Windows, the standalone window appears on the taskbar as **Koru Bots**
with the first face from the workspace bubble. If no Bot is available, it uses
the robot icon. Right-click that icon to choose **Show floating chat**,
**Open workspace**, or **Pin to taskbar**.
The pin opens or restores the Bots window even when Koru is hidden in
the notification area.
The same Koru installation runs both windows. The floating bubble stays
off the taskbar.

You can close the main window and continue in Bots. On a desktop with a
notification area, Ctrl-click the main window’s close button to hide it
while Bots stays open. Use **Open in main window** on a chat’s menu to
bring the main window back. Opening a document or settings from Bots
also brings the main window forward.

Both windows show the same sent messages. Each keeps its own unsent
words. Switching workspaces changes the list and clears the search and
filters. Return to the original workspace and select the conversation
to resume your draft while the window is open.

#### Keep Bots above other apps on Windows

Right-click **Bots** on the rail and choose **Open as floating chat**.
The workspace bubble shows up to four of your most recently active Bots.
Ties follow the order in the Bots list. Click the bubble to open the workspace’s
chat list. Drag a bubble to move it. If its chat is open, the chat hides while
you drag and reopens beside the bubble when you let go. Your draft stays
in place. Hover over the bubble to check the workspace and how many
cards are waiting. The number includes low-priority results and pauses
in Rooms without a lead. Click once to open Bots. If another window
completely covers the chat, one click brings it back to the same conversation
or Inbox card. Clicking the bubble while the chat is visible closes the chat.
If you close the floating window while reviewing **Inbox**, reopen it from
the shared bubble to return to the same Bot filter and card, as long as
the card is still waiting. Koru remembers this position for the current
session in that workspace.
You can also choose **Show floating chat** on the rail or from the
Koru Bots taskbar menu.

The right-click menu opens on the same side of the bubble as its chat.
If you move the chat, the menu follows its new position on that display.

Choose **Open workspace** to bring Koru forward. On the workspace bubble,
choose **Bots** to give a Bot its own bubble, or **Rooms** to open a Room
in the main window. In either list, type part of a name to select a match,
then press Enter. Use the arrow keys to move through a long list.

Right-click the workspace bubble and choose **Change avatar** to use a
specific Bot’s face. This also changes the running **Koru Bots** window’s
taskbar icon. A closed window’s pin keeps its original artwork.
The choice is saved for this workspace on this device.
Choose **Automatic** to show the group of recent Bots again. The
bubble still opens the same chat list and shows the same notifications.
Individually floated Bots keep their own faces.

The face moves while a Bot in the bubble is working, unless you’ve
turned off animations in Windows. A dot on the corner means there’s
an unread reply. A count takes its place when cards are waiting.

At 600 pixels wide, the floating conversation and Inbox show the Bots list on
the left if the display scale leaves room for both columns. The list highlights
the Bot you're chatting with, or the open thread if its row is visible under
that Bot. Widening the
list alone opens the most recently active Bot beside it. If the list is
filtered or no Bot is available, Inbox fills the right pane. Double-click the divider to switch between the list and a narrow rail of
avatars. You can also drag the divider toward the list edge to collapse it to
the avatar rail, keep dragging to hide the rail completely, or drag it back to
expand it. In the Bots list’s **⋯** menu you can also choose **Hide rail**
(or press Ctrl+Shift+E). When the rail is hidden, select **Show rail** at the
start of the conversation or Inbox header (or press Ctrl+Shift+E) to bring it
back to its previous state. Three dots appear while the conversation loads,
including when the only history is a group of routine runs.
Use the chevron beside the Bot’s name in the conversation header to see
its threads. You can switch threads while the avatar rail stays narrow.
**Browse all** expands or reveals the rail to display the full thread list
beside the chat.
Select **Context details** in the header or press Ctrl+J to open the panel on
the right. At 800 pixels and wider it sits beside the conversation.
At narrower widths it floats over the conversation. Press Ctrl+J again
to close it.

Drag the floating chat by its header to move the bubble with it. When the
Bots list is beside a conversation or Inbox, you can also drag the
**Bots** title or the empty space beside it.
When you let go near a screen edge, the bubble can switch sides to stay visible.
Drag an edge or corner to resize it. Each bubble remembers its own chat
size and rail state. On a smaller display, Koru fits the chat to the available
space and keeps your preferred size for larger displays.

Hover over a button in the floating chat header to see what it does.
When the chat list is hidden, use the back arrow or your mouse’s Back
button to return to it. In two columns, Back moves focus to the list
and keeps the conversation or Inbox open beside it. If you’re viewing
a card, Back returns to the conversation or Inbox first.
The mouse’s Forward button retraces those steps until you choose a new chat.
Select the arrow pointing up and right to
open that conversation in the main Koru window. The small chat closes
once the main window opens the conversation. The bubble stays available.

Use the search field to find a chat by name. Open **Inbox** at the top
to see your waiting cards first. Reading a conversation leaves its cards
waiting. Use the down arrow in a floating conversation to switch threads
or choose **Browse all** to search older threads. In two columns, the
thread list opens beside the current conversation.
Use F6 to reach the window controls, then Tab and Enter to choose one.
Escape dismisses an open menu or card before leaving the chat.

Switching workspaces opens the new workspace’s list, with Inbox beside
it in two columns. Koru
remembers where you placed the bubble in each workspace. Right-click
the shared bubble and choose **Close bubble** at the bottom of the menu to turn
it off there. Koru and individual Bot bubbles stay open.
**Hide until activity** takes it off the screen temporarily.
It comes back when a card or reply arrives, even in another thread of
a Bot. It also comes back if Koru cannot finish checking for changes.
On the next launch the bubble is visible again.

With a notification area, Ctrl-click the main window’s close button to
hide that window while you keep using the bubble. Closing the last
ordinary window exits Koru even when the bubble is still on screen.

#### Start a Room

Select **+ → New room** in **Bots**, the standalone Bots window or
the floating chat list on Windows. Enter the topic and choose two to
eight Bots. Use **Find bots** to narrow the list. Everyone in the Room
can read its whole history.

The first Bot you pick is the lead. To choose another, open **Lead** and
select it. Choose **Create room**. In the main window, select the faces
in the page chat header or choose **More actions → Members** to see
who leads and choose another Bot. The standalone and floating Bots
headers list the members and identify the lead. If creation has no
confirmation, **Retry** checks the same request. Older services that
cannot create a Room leave **New room** out of the **+** menu.

The **Lead** label beside a speaker’s name shows who currently leads the Room.
The lead answers first when you don’t name anyone. Select a Bot with
`@` to ask it directly. After it replies, that Bot answers your next
unaddressed message. If the Bots pause after four handoffs, open
**Inbox**. There’s one card for the Room under the lead.
Choose **Continue 4 more rounds** or **Stop here**.

In the Windows cloud preview, send plain text to a cloud Bot in a Room.
Each reply uses the current request and recent Room messages. Private
chats, signed-in connections and attachments stay out of the Room reply.
If a Bot can’t answer, its error appears beside its name in the Room. Mention that Bot
again to try again.

On Windows, right-click an active Room in **Bots** and choose **Open as
floating chat**. The bubble shows the same participant avatars as the
chat list. Click it to open the Room. An unread dot belongs to that Room,
and its Inbox cards stay with the lead Bot. Choose **Close bubble** from
the bubble’s right-click menu to remove it from the desktop.

#### Keep one Bot in its own bubble

On Windows, right-click a Bot in the list and choose **Open as floating chat**.
This option appears when the Bot doesn’t already have its own bubble.
In the Bot’s full thread list, open **…** and choose **Show [Bot name] as a bubble**.
You can also drag
its row out of the window and release it on the desktop. Dragging
onto a pane inside Koru still opens the Bot in that pane.

Click the Bot’s face to open its chat. You can float several Bots.
To put one back, choose
**Close bubble** at the bottom of the bubble’s right-click menu, or drop the
face onto the shared Bots bubble. This closes only that Bot’s bubble.
Its conversations remain in **Bots**.

Closing Koru’s main window leaves the bubbles and their open chats on the
desktop. Select a bubble to keep chatting. The arrow in a floating chat
brings the main window back. Quitting Koru closes the bubbles too.

Choose **Keep on top** in a floating chat or its Inbox to keep that
window above other apps while you work. Choose **Unpin window** to
return to normal window stacking. Each open chat has its own pin.

Each face counts its own cards. The shared bubble counts the rest.
Both use the same accent color for results to read and questions to answer.
A paused Room counts once, on its lead. If the lead is archived or
the Room has no lead, the shared bubble counts the pause. **Inbox**
always shows the full list.

A Bot’s bubble normally stays with its workspace. Switch back to see
it in the same place. A **Global** Bot’s bubble follows you between
workspaces in the same profile. It keeps one position. If you hide a
bubble until a card or reply arrives, new work for that Bot brings it
back. Switching workspaces alone won’t bring it back. Quitting Koru
ends a temporary hide.

#### Review what needs you

Choose **Inbox** at the top of **Bots**. The list starts with **Needs me**
for waiting cards, followed by **In progress** for active work and
**All threads** for the remaining conversations. Empty sections disappear.
When the list still has threads but no cards need attention, a short
message above the threads confirms you're caught up. It stays hidden
while you search.

Use **Search Inbox** to filter all three sections at once. Search by Bot,
thread or routine name, or by the text of a waiting question. Inbox search
skips a routine’s instructions and result text. Choose **×** to clear the
search. Open a thread and use Back to return to the filtered list.

When you save a new routine name, Inbox uses it for waiting results
and search. Renaming leaves the results and their read status intact.

One conversation can have several cards. You can answer a question,
approve or decline a request, retry or stop a failed start, read a
routine result, or continue or stop a paused Room. A Room appears once,
even if it has several Bots.

Choose a row to start there or **Review** to start at the top. The number
on **Review** counts waiting cards that match your search.
The queue puts higher-priority items first, then questions and decisions
before results at the same priority. The oldest item comes first in each
group. Several results from a routine share a row. Open it to see the
oldest one.

When the filter chips fill the row, open **…** to see the remaining
filters and their waiting counts. Choosing a Bot there brings its chip
into the row when there is room.

When review moves from one Bot to the next, a brief notification names
the Bot you finished and the one you're reviewing now. The card stays
in place as the notification fades.

Open a result to see the Bot’s card. Choose **Back to Inbox** or use
the window’s Back command to return to the list.
Drag across the result or double-click a word to select it. Copy the selection,
or choose **Add to chat** (`Ctrl+L`, `⌘L` on Mac) to put it in the Bot’s main
chat as a quote. You can add a comment before sending.
In the desktop Inbox, the blue number beside the reply field shows how
many cards are waiting for that Bot. Select it to open the Bot’s main chat.

Beside the routine title, choose the chart icon to **View metrics** or the
pencil to **Edit routine**. Use Back to return to the card. The next run
appears below the title, alongside the time and usage for this result.

In a floating Inbox, select a routine’s name to filter its Bot’s waiting
results. Use the pause icon beside the next run to pause the
routine without clearing results. Select the play icon to resume it.

Select the run duration or token count to see reported usage and open
**View metrics**. Choose **…** to edit the routine or clear results.
You can also right-click a result row for these actions.
When you scroll a long result, the reply field and actions stay at the
bottom of the window.

In a floating Inbox, **+** inserts a file or folder path into the reply field.
The file stays on your computer. You can edit or remove the path before
sending. The microphone dictates into the draft. Stop recording and
review the words before choosing **Send**.

In a Bot’s **Main** conversation, choose the number beside the composer
to review cards right in the chat. Choose it again to close the card.
Right-click the number to pick a routine. A card attached to an
assignment stays in its conversation.

If the Bot's provider disconnects, Koru can still accept an ordinary
answer or approval and resume the work later. If any question in the
form asks for a secret, wait for a live connection. A failed send leaves
your draft on the card.

Use the arrows beside the card number to move through the review.
**Next** leaves the card waiting. At the end, choose **Review**
to make another pass through anything you left. New work can change the
list while you read. Your open card stays in place.

If someone answers a card in another window, it says **Already answered**.
You can copy or discard any text you typed. If you moved on, find that draft
under **Not sent**. These drafts stay in this window until you close it.
They do not add to the count.

Right-click the composer count or a card's Bot heading to choose a routine
or clear results. **Clear all** affects only the results counted for that Bot
when the menu opened. When you clear the last waiting result for a Bot
during review, its filter disappears and the Inbox moves to the next
waiting card. If nothing is left, you return to the unfiltered Inbox.
Hover over a result or focus it with the keyboard, then choose **…**
to open the routine’s options. Click outside the menu or press **Esc** to close it. You can clear
the routine’s results, pause it, open its instructions or show its metrics.
The confirmation opens with **Cancel** selected. Select **Don’t ask again when
clearing routine results** and confirm **Clear** to remember that choice for
this profile on this device. Future clears use the results counted when you
chose the action. **Clear and pause** always asks for confirmation. Choose it
to clear the counted results and pause future runs of that routine.
A deleted routine keeps its earlier results but has no settings to change.

You can also right-click a routine in the Bot's **Routines** tab and choose
**Edit routine** to open its settings. To rename it on the instructions
page, choose **Edit instructions** and click the title. Press
**Enter** or click back into the page to save. Press **Esc** to cancel.
Changing just the title leaves the instructions and schedule intact.

Choose **High**, **Normal** or **Low** when creating or editing a routine
on a Bot that supports priority. The editor checks the Bot’s current device or Pod.
High puts its cards first in the queue. Low puts them last. All three
levels count. Changing the level
leaves the card you are reading in place and reorders the others. New
routines default to Normal. A Bot cannot choose a level for you.

If you change a routine’s level together with its instructions or schedule,
Koru waits for the Bot to confirm the level before saving the other edits.
If the other edits fail, **Retry** sends those edits. A level you change in another window stays in
effect when you save only the title here.

Select the date beside **Inbox** to open the calendar, even when cards
are waiting. A dot marks today and a shaded tile marks the selected date.
Choose a day with activity to see its recorded outcomes in your local time.
The month arrows skip empty months. Select today's date or **Go to today**
to return to the live Inbox. **Handled** shows
accepted answers, approvals, declines, replies and results you marked
done. Expand **Cleared** to see dismissed results. Each list has its own
pages. Open a card to read it or follow its conversation link.

The counts on the empty queue stay with this window's session. A result
appears once, on the day of its latest outcome. If you clear a result
on Monday and reply in the conversation on Tuesday, it appears under
Tuesday's Handled. A late send from the old card leaves it under
Monday's Cleared. Answers from before Koru began recording their time
are absent.

Each Bot has its own **Main** chat with you. A shared Room has its
own conversation. Only the Bots you add to that Room participate.

In the Bot’s context pane, choose **Threads** to see its conversations
and Rooms. A conversation without a title uses the first line of its
opening request. Select a thread to open it in a tab and keep **Threads**
selected. **Routines** shows the
Bot’s recurring work and **Artifacts** lists its results.

To write in an existing document, type “Write our findings under” followed
by a space, then use `@` to choose the page. The Bot receives the link
where you placed it. Linking a page leaves the Bot’s **Access** settings
unchanged. If the Bot can’t edit the page, it should ask for access.
It should create a separate page only when you request one.

In ordinary chats a Bot can ask other Bots in side conversations.
A small grouped receipt shows who was messaged and how many have
replied. Returned answers appear beneath it, named by their sender. Click a Bot
in the receipt or reply heading to observe that exchange. Conversations between
Bots are read-only; continue your own discussion in the originating chat.
Assigned work stays with the Bots you choose. In a shared Room, you
can address a participant with `@`. See [Working with several Bots](#working-with-several-bots).

In a Bot’s main chat, consecutive quiet updates such as finished Routine
runs appear together. Select the summary to see the individual updates.
Work in progress and items that need your attention stay visible separately.

Bot chats follow new replies at the bottom. Scroll up to read earlier messages
without being pulled away; return to the bottom to follow again. Sending does
not lift your message to the top or add an empty area beneath it. The model
picker shows context statistics once the conversation has started.

Changing the model while an answer is in progress keeps the activity line and
**Stop** available. A five-second notice confirms that the selected model
applies to your next message. Reopening the conversation also restores the
in-progress reply and its Stop control.

Bot references show a subtle background on hover. Click them to navigate;
they do not open a URL preview tooltip.

Web links in replies keep their text and destination if the site icon
cannot be loaded. Links in tables use the full cell width for text.

Bot replies default to concise, conversational answers. Ask for more detail
when you want it. This guidance lives in the editable shared session
instructions and applies only to Bot conversations.

The Bot's messages have a subtle background. Bot chats use a narrower centered
column, with both sides' message bubbles limited to 80% of that column; short
messages fit their text. The animated avatar and current activity appear below
the latest reply while the Bot works.

The activity words shimmer gently and follow observed work: waiting to start,
thinking, searching, reading, or typing as the answer arrives. Tool activity can
name a page or Bot already known to the workspace. The label does not generate
another AI response. Working rings in the Bots sidebar animate like the tabs.
Reduced motion keeps the face, label and rings still; the activity line disappears
when the response ends. Waiting to start means the request is queued, not that
the model has begun answering.

Hover over a reply to show its anchor in the bottom action row, or reach it
with the keyboard. Reply action buttons show their names on hover. The anchor
opens that reply's retained work history with all calls collapsed.
Expand a call to inspect its results and copy values; close the modal to return to
the conversation. Questions or approvals needing your answer remain visible
in the conversation. Tool details are currently
available only for activity observed while that conversation is open.

The activity line uses the current tool action, for example **Reading Top News
Today**, **Asking Scout** or **Creating daily news routine**. Koru uses names
it already knows and falls back to a general action when the event provides
less detail. Producing this label does not make another AI request or consume
additional model tokens.

Messages arriving in the same conversation while a Bot is answering wait for
its next turn. Bot chats do not offer branching; use **New thread** to
start another discussion.

Saved outputs appear as cards beside the conversation. Main also lists outputs
from the Bot's other conversations under **Artifacts**. Open a card to view its
page. A Bot's words alone do not count as a saved output.

When a Bot saves a page, a note in the conversation names the Bot and
the page. Repeated edits leave one card. In a Room, the last Bot to
change the page gets credit. If a Bot creates another Bot, the note
names both Bots and no page card is added.

If a save was interrupted and Koru cannot verify it, the task waits
for you. Check the page and its version history before choosing
**Continue**. Koru keeps the original request closed. Ask for a new
change only if you still need it.

Ask a Bot to create a routine, then choose **Routines** in the context pane to review the
timing, time zone and separate access. New routines start on; existing paused
routines stay paused. **Run now** requests one occurrence without changing that setting. History
shows what actually happened, including missed or busy occurrences, and keeps
each occurrence's own reply. In **Runs**, a failed row shows the reason Koru
recorded. If Koru couldn’t finish provider setup, check
the Bot’s provider and model in **Settings**. A failed run leaves the next
scheduled run in place.

Select a completed result to review that exact
result above the Bot's main composer. This view has **More** for long
results. To work through pending results, use [Inbox](#review-what-needs-you).
**Done** marks a result read and keeps it in history. A reply from its card
goes to the Bot's Main conversation. A result cleared before you send stays
cleared, and your text stays available to copy. You can still respond to
an earlier result from its conversation.

While a result from history is open, type in the main composer to ask the Bot to act on it.
The result is attached to that message and leaves the queue once the message
is accepted. A failed send keeps your message and context. The short reply line
above your sent message opens the original result again, so you can act on it
again later. Opening a handled or skipped result does not add it back to the queue.

You can also ask the Bot to run an existing routine. It
requests the run and briefly confirms whether it was queued or skipped; the
routine does the work in its own conversation. Later runs keep that same
conversation, named for the routine.

A routine starts with default access, without inheriting broader Bot access.
Pause it to change access in the pane. Floating timing follows the device's
time zone; a selected fixed zone keeps its own timing. If Koru cannot confirm
a control's outcome, **Retry** repeats that same request.

The first enabled routine offers to start Koru at login when you open Routines. Accepting changes
the existing device setting; declining leaves it unchanged. Routines need the
Koru Agent running, but the window may be closed. Missed scheduled work does
not run later to catch up.

Bots use the native engine in ordinary builds. Old Bot data is not converted
or deleted; it does not appear in this runtime. Connection screens and remote
Bot access remain later work. You can archive a Bot or move it to
Trash. In Trash, you can restore it or delete it permanently.

### Assign a document, paragraph, selection or task to a Bot

On Windows, open the **…** menu beside the document title and choose
**Assign to @** to hand over the whole page. For a smaller request,
right-click a paragraph or selection and point to **Assign to @** to
see the Bots beside the menu, or press **`Ctrl+Shift+A`** (`⌘⇧A` on macOS)
from a paragraph, selection, document title, or selected task. On a task,
choose **Assign to @** to open the same list.
Pick a Bot or choose **New bot** to create one. If the list is long,
scroll down to find **New bot** below the last Bot. You can also type
`@` in a paragraph and choose a Bot, or type `/assign` in a paragraph or
a list item and choose **Assign to @** from the slash menu: the typed
command is removed and the same list opens for that line. The slash menu
does not offer it on a document's title or from a row's **+**. Review the quoted
text and add instructions if you want to. Work starts when you
submit the dialog. Enter adds a new line. Ctrl+Enter submits.

The containing document or task list appears under **Context**. Remove
its chip to leave it out of the prompt. Use **Add context** to supply
other documents, files or images. These choices leave the Bot's existing
workspace permissions in place. If sending fails, retry from the same
draft to keep your instructions and files.

Koru adds a link on the document title, at the end of the last selected
paragraph or on the task. Your text stays in place and the task keeps
its check state. The link shows progress and the result.
If the Bot is unavailable, you can
still read the saved label. Removing the link keeps the conversation
and its results.

To link to an existing conversation, type `@`, highlight a Bot, then
type `#` and choose the thread. This adds a link without sending a
message. Backspace over the `#` returns to the Bot list. Escape cancels.

Select a link to open that conversation over your document or task.
The arrow opens the same conversation in a tab, including your unsent reply.
Press Escape in the conversation to return to the link.

Look for a Bot face in the lower corner of the page or task list. It
appears while a linked conversation is open, a Bot is working, a reply
is unread or a decision is waiting. The number counts conversations
that need you. The green dot means a Bot is working. A new answer adds
an outline until you read it in any window. A question alone changes
the count. Copies of links from other pages still open their threads
but the face tracks work started here, even if the link is out of view.

Select the face to open the conversation. If there are several, choose
one under **On this page**. Conversations waiting for you come first.
You can also reach it with F6 and press Enter. This small chat keeps
your AI pane and its draft in place. On a narrow page the chat covers
the page. Use **Open in tab** for more room or press Escape from the
conversation to close it. Your unsent reply stays with the thread.

Right-click the link for more actions. **Add follow-up…** puts the
cursor in the reply field. **Copy thread link** gives you a link to
the conversation. You can also open the current result or stop active
work. Removing a link affects only the copy you selected.

When a decision is waiting, select the link to answer the question,
review an approval, retry a failed start or continue a paused Room.
The same card appears in **Needs me**. Answer once in either place.
To read the conversation first, use the back arrow. Select the link
again to return to the decision.

Use the conversation to ask a follow-up or stop the Bot.
If work stops or fails, review any partial results before choosing
**Retry**. The conversation keeps the files you sent. You can also
find the conversation in the Bot's Main chat.

If the source still exists but its link is missing, open the conversation
and choose **Link to origin** to put the link back. If the source is
unavailable, check access to its workspace. A removed paragraph or task
must be restored before you can link it again.

### Find results from a Bot

The link shows the most recently updated Koru page the Bot produced.
If there is no page, it shows the latest file or image. A count such
as **+2** means there are two more results.

Select the Bot's name to read the conversation. Select the result title
to see all linked results, even when there’s only one. Choose a result
to open it, or use the first row to read and reply in the thread.
In the chat, select the result under the title or open **Artifacts**.
Choose **Thread** to return to your reply.
Stopping a reply keeps results that the Bot has already published.

### Working with several Bots

Choose **Assign to @**, select a Bot, then choose **Add bot** to bring
in another specialist. You can select up to eight Bots. They share the
conversation and its context. The first Bot is the lead and answers
first unless you select a different reply order. Choose the members
before attaching files. To change the list, remove the files first
and attach them again after your changes. Choose **Assign & open room**
to start the work and open the shared conversation over its source.
Use **+** in the header to add another Bot later. The header shows
the members and lead. Open **…** to choose the lead, view metrics or
move the Room to Trash. Use **Stop** to stop active work.

Select a participant with `@` to direct your reply. To address everyone,
choose **Everyone** in the picker or type `@all` or `@everyone` followed by
a space. Koru inserts a mention for each active member. You can remove
individual mentions before sending. Each Bot receives the message once,
even if you mention it twice.

Different Bots can answer at the same time, whether you mention them
together or in separate messages. When capacity is limited, remaining
requests wait for a slot. Replies appear as they finish. If a Bot fails,
the Room shows its name and the error in the conversation. Other Bots
can still answer. Mention the failed Bot again to try again.

If you leave the message unaddressed, Koru sends it to whoever posted the
last completed reply. The lead answers if nobody has replied yet.
Messages addressed to a busy Bot wait for its next turn.

Typing a name in ordinary text adds nobody. When a Bot suggests
another specialist, you decide whether to add them. A name like
`@Tres` in a Bot's reply is a reference. To ask Tres to respond,
select Tres in the mention picker and send your message.

To have a cloud Bot pass a request to another member in the preview,
select Claudio in the Room’s mention picker, then type
`Message Tres: Please introduce yourself.` Leave Tres as plain text.
Claudio posts the request in the Room with Tres’s avatar and name inline.
Tres replies in the same Room. The name
must match one other active member. For a follow-up, ask “Can you ask Dos
to tell you a joke and you rate it from 1 to 10?” Dos answers in the
Room, then the asking Bot receives the joke and posts its rating.

Hover over a Bot reply to see its actions on the right. In a narrow
chat the actions appear below the reply when they need more space.

After four handoffs between Bots, the Room waits for you before the
next one. Choose **Continue 4 more rounds** to let them carry on or
**Stop here** to clear the pending handoffs. Sending your own reply
also starts a new allowance. Work you send takes priority over Bot
handoffs waiting in the queue.

Permanently deleting a Bot leaves the shared history and results in
the Room. If the lead is gone, pick a replacement or address a
remaining participant. If no Bots remain, you can still read the
conversation and open its results. Choose **Rooms** in **Bots** to find
it even if the original link is gone. Add a Bot to resume work.
Right-click a Room in **Bots** and choose **Archive** to hide it from the list.
To bring it back, open the Bots **…** menu, select **Show archived**, then
right-click the Room and choose **Unarchive**.

To remove a Room, right-click it, choose **Move to Trash**, then confirm
**Move room to Trash**. To restore a Room or confirm **Delete room**, open the app's **Trash**
and choose **Rooms** in the header menu. Permanent
deletion removes the conversation and its shared files.

### Where a Bot works

A Bot normally works in its own workspace. If a Bot is available across
a profile, Koru keeps the workspace where you sent each request. Retrying
a send after switching workspaces keeps the original destination. Work
on a page or in a Room stays associated with that page or Room. A Bot
can only save to places where you can write.

On a request that can use the whole profile, you can ask a Bot what
needs your attention across workspaces. It can read each waiting card
once, including questions and Routine results. You still choose how
to answer. It can also look up another active Bot’s Memory page, seen
lists, Routines and conversations in that profile. These reads do not
give it permission to change that Bot’s settings or Routines.

For work across a profile, a Bot can also put pictures on a page, save
and compare versions, restore a version and find or create a file’s note.
The Bot’s page editor and version tools work on pages. They can’t edit
a file’s note, and finding an existing note gives the Bot no extra access.
It can use existing tags when creating or editing a page. If it names a
missing tag, the whole change stops. Make the tag in that workspace or
ask the Bot to use one that already exists.

An existing note or a picture that already matches stays out of the
Bot’s results. If a change was interrupted and Koru can’t confirm it,
check the page and its versions before asking for another change.

When a Bot passes along work limited to one workspace, the next Bot
keeps that limit. If a workspace is no longer available, check the
conversation for the reason the request couldn’t run.

A Bot working across a profile starts limited tasks in a separate folder
for each workspace. Files there stay for the next task with the same
limit. An agent with access to your files can still open other files
by path.

## Bot settings on Windows

Choose **Settings** from the Bot’s **…** menu. Switch between **General**,
**Library**, and **Access** without losing your edits. A dot beside another
tab means it still has unsaved changes. **Save changes** and **Discard changes**
apply to the tab you’re viewing.

In **General**, edit the name, pick a quick avatar, or choose **Change avatar**
to browse styles. **Use avatar** previews your choice in General. Save to
update the Bot everywhere. You can also change the model and permission
defaults for new conversations. The Bot keeps the provider chosen at creation.
The model picker shows favorites for that provider. Starring a model updates
your favorites immediately. Switching accounts applies to this Bot’s next run.

**Pause bot** and **Resume bot** take effect independently of Save. You can
copy the working folder path or choose **Change…** to start a folder change.
Moving the folder can move the Bot’s files and start new chat sessions.
Discarding edits won’t undo a folder move.

Use **Access** to choose which pages the Bot can edit through Koru and whether
it may ask other Bots for help. The provider controls its own tools and
connections separately.

### Moving a Bot to the cloud on Windows

In the Windows preview, choose **Move to cloud** from the Bot’s menu or
from **Profile** in its context pane. Check the source workspace, Koru
Cloud sync account and destination Pod. If Koru asks for a Koru account,
choose Google, Apple, or email in the dialog. Complete sign-in in your browser
and return to Koru to continue with the same Bot. Signing in to
an agent such as Claude leaves your Koru account unchanged.

To move a group, open the **…** menu beside the **Bots** heading. Choose
**Move all bots to this device** to bring back the workspace’s hosted bots,
or **Move all bots to the cloud** to choose one Pod and mode for its eligible
local bots. The group move skips archived bots and asks for sign-in as each
provider needs it. If a move stops, completed bots keep their new location.
Run the same action again to move the remaining bots.

For OpenCode, pick an integration and a named model in the Bot's main
chat. For Antigravity, pick a named model. If the Bot uses **Default**,
the move opens the model picker. After choosing, select **Move to cloud**
again. Complete the selected integration's sign-in in the move card.
For DeepSeek, choose **Use DeepSeek connection from this device** to save
your active local OpenCode API key for this Bot on the selected Pod. You
can also copy a DeepSeek key and choose **Paste API key**.
The Pod verifies the model before the Bot moves.

Open **Destination Pod** to choose where this Bot should run. Check the
name, status, region and short ID. Pods marked **Offline**, **On hold**,
**Full** or **Unavailable** stay visible but cannot accept a move.
**Light** means only Light slots are available. If your Bot needs Desktop,
that Pod shows **Desktop full**. If a Pod restarts, reopen **Move to cloud**
to refresh the list. Reconnecting a Bot keeps it on its original Pod.

Choose **Light** for chat and Routines or **Desktop** for browser control
when available. Pod capacity is checked separately for each Pod. Expand
**Tools from this PC** to grant access to specific tools for chat. No tools
are selected initially. Review the choices and confirm the move. After the
move finishes, scheduled Routines and Pod restart recovery can run while
your PC is off. Tools shared from this PC require it to be online. Reopen
Koru to chat or take control of the Desktop.

Use the Bot’s main chat while it’s on a Pod. The Windows preview doesn’t
support starting a separate chat thread for a cloud Bot yet.

If the cloud agent can’t use the model named in the move card, your Bot
stays on this device. Choose another model in the Bot’s main chat, then
try the move again. The move uses the chat’s selection even when the
Bot’s profile shows **Default**.

The Bot’s context pane shows its Pod name when available. Open **Profile**
to see the Pod and current mode together. After a restart, **Reconnecting
to cloud…** means Koru is trying to reconnect to the existing Bot.
The blue dot and **Inbox → Needs me** both include Routine results waiting
on the Bot’s current Pod. Results from local Bots appear alongside them.
Choosing **Done** confirms that result on the Pod. New runs of the same
Routine can still add results while you review earlier ones.
After reconnecting, allow a moment for the Inbox to refresh.
To schedule a repeating task in the cloud, send a message such as “Run a
routine every 5 minutes to ask me a random question”. The **Routines**
list refreshes when the Bot replies. Repeating that request keeps the
existing schedule.
**Move local** returns only this Bot to your device. Other
Bots can keep running on the same Pod, including Bots from other workspaces.

If the connection is lost, Koru keeps the Bot reserved while it checks
whether the cloud copy can still run. In the preview, an operator can
verify that it stopped and recover its latest Routine data. When the Bot
shows **Ready to move local**, choose **Move local** from its menu or
**Move to this device** under **Profile → Location** to finish the return.
Review paused Routines before enabling them.

For a simulation, choose **Test Pod checkout** in the Bot’s menu.
In **New Bot**, choose **Cloud → View plans in browser**. Choose Shared or
Full VM and a size to see its resources and monthly price. The local rehearsal
offers Micro and Small in both families and a seven-day trial for eligible
accounts. Hosted Nightly offers Shared Micro with a test payment.
Choose **Return to Koru** from the ready screen. A new Bot draft stays open.
For an existing Bot on hosted Nightly, select the assigned Pod and confirm
**Move**. Local checkout simulates the subscription and keeps the Bot here.

If an internal test build asks you to **Connect to the Cloud Bots test**,
use the same test account in Koru and the dashboard. Choose **Connect desktop**
in the browser, then **Check plan** in Koru. The connection lasts 15 minutes.
Shared Pods offer **Test Light**. Full VMs also offer **Test Desktop**.
Both simulate deployment. Your Bot stays where
it is and its Routines keep their current schedule.

On Cloud Desktop, select the desktop thumbnail beside the Bot’s name
in the context panel. If the Bot reports a blocked page or needs you to sign in,
you may also see **Take control** below its reply. Both open the same
viewer. While the viewer has control, the thumbnail keeps the last frame
it received. It updates again when the preview stream resumes. After
you’ve checked the page, return to chat and tell the Bot
whether to continue. Some sites may still deny access.

### Make a Bot available across a profile

In **Bot settings → Access**, turn on **Available in every workspace
in this profile**. This switch takes effect immediately. If you don’t
see it, check that the Bot is active and your Koru service is up to date.

The Bot now appears as **Global** in the Bots list. You can assign work to it,
invite it to a Room and answer its cards from any workspace in the
profile. Answer a card once and it leaves every list. A workspace name
beside the sender shows where a request began. The Bot keeps its original
home for its Role, Knowledge, Memory and Routines.

A global Bot can read what you can read across the profile and create
pages where you can write. By default, it can edit its own pages and
the ones you select. **All pages** lets it edit any page you can change.
Save page access changes with **Save changes**. These limits apply to
Koru. If the Bot writes something to a file on this computer during
work across the profile, it can open that file later, even on a task
limited to one workspace.

Turning the switch off returns the Bot to its home workspace. Koru keeps
the original limits of waiting requests. Work that can no longer run
where you sent it stops with an explanation.

## A Bot's Library

Open a Bot, then **Settings → Library**. **Open role page** opens its standing
instructions as an ordinary page. Under **Knowledge**, add up to 16 pages from
the Bot's home workspace and use the arrow controls to put them in order.
**Save changes** applies this list to new tasks. An existing task keeps the versions
captured when it started. A page can be both the Role and a Knowledge source.

Retrying a task reads its context again. When Koru automatically retries a
refused task, it keeps the pages selected for that task separately from the
Bot's Role and Knowledge. A selected page remains selected if it also appears
in the Library. If Koru cannot verify that selection, it leaves the failed
reply for you to retry.

Knowledge supplies context. It does not grant permission to edit those pages;
the separate **Access** settings control that permission. The Knowledge draft
also stays separate from unsaved Access changes. **Discard changes** returns to
the last list read from the Bot, and **Reload Library** reads its current list
without throwing away a different draft.

If a save's reply is lost, **Retry** sends the same change again. Editing or
discarding that pending change is unavailable until its outcome is known.
If someone else changed the Bot, your draft stays visible while its current
settings reload. Archived Bots let you read and open their Library pages,
but cannot change the list. A Bot in Trash has no Library editor.

In a Bot conversation the context pane shows **Threads**, **Routines** and
**Artifacts**. Open **Settings → Library** to manage pages. On narrow windows
the context pane floats over the conversation. Press Escape or click outside
to dismiss it. F6 reaches its controls. Tab and Shift+Tab move between them.

### A Bot's Memory

Memory is an ordinary page in the Bot's home workspace. Create a page with the
normal page editor, then open **Settings → Library → Memory** and choose
**Choose a page…**. The picker excludes the current Role, Knowledge and Memory
pages. Selecting a page saves the binding; Role and Knowledge stay as they are.

**Open Memory page** opens the bound page for normal reading and editing.
Removing the binding leaves the page and its content in the workspace. Choosing
a different page changes the binding without deleting the previous page.
There is no special fact list or Memory creation workflow.

If the save's reply is lost, use the Library's **Retry** action to repeat the
same request. A concurrent change keeps the current binding until Koru can read
its actual revision. Archived Bots allow reading and opening their pages but
do not allow changing their Library.

## Chatting with a local agent

Press **New chat** and open the model chip. Under **Local agents** are the
coding agents installed on this computer — Codex, OpenCode, Claude, Kimi,
Grok, GitHub Copilot, Qwen Code, Antigravity, Muse and Devin — each with a word when it is not ready (*Not installed*,
*Signed out*, *Needs a supported version*). Pick one and the chip reads its
name. Codex, OpenCode and Antigravity can also list their models: the small
arrow at the end of the row expands them (OpenCode groups them by provider),
and picking one puts it on the chip after the agent's name. Type and press
Enter.

**Muse** uses `muse acp` for chats. Koru leaves the parent process's
`CODEX_HOME` out of Muse sessions so a separate Codex account's skills
directory cannot block startup. Sign in with `muse login`.

**Antigravity** is Google's Antigravity CLI, the same `agy` command in a tab
and in a chat (`agy acp --stdio`). Koru looks on your `PATH` and where its
installer puts it (`%LOCALAPPDATA%\agy\bin\agy.exe` on Windows,
`~/.local/bin/agy` elsewhere). A chat needs `agy` 1.5.30 or newer; if yours is
older, Antigravity reads *Needs a supported version* — run `agy update` and
refresh status. Sign in with `agy login`; until you do, Antigravity reads
*Signed out*. The Antigravity agent terminal still opens `agy` itself.

**Devin** is Cognition's Devin CLI, the same `devin` command in a tab and in
a chat. Its installers leave it off your `PATH`, so Koru also looks where
they put it: the standalone CLI first, then the copy inside the Devin desktop
app. A chat needs Devin 3000.11.1 or newer and uses the first copy that is;
if none is, Devin reads *Needs a supported version* — run `devin update` (or,
for the desktop app's copy, update the app) and restart Koru. Sign in with `devin auth login` (Koru never asks for or reads
your Devin credentials); until you do, Devin reads *Signed out*. A Devin chat starts in Devin's own *Code* mode, which makes
file edits in the folder without asking and still asks before running a
command.

The agent answers in the chat, as Markdown. While it works, each tool it uses
is a row inside the turn with the agent's own words — *Working — Read
koru.bat* — and afterwards the row keeps only what kind of thing it was, how it
ended and when. When the agent asks permission, the row shows the choices it
offered; nothing happens until you answer, and a rejection is the safe answer.
**Stop** cancels the turn even while the agent is silent.

Open a tool row to inspect its Input and Output. JSON objects and arrays are
formatted as code. **Copy output** copies the complete result retained by Koru,
including text hidden by display folding. Tab reaches Copy and Enter or Space
activates it. If the provider itself shortened a result before sending it,
Copy cannot restore the missing part.

The agent runs on this computer with its own account and settings, in your
home folder, and stays alive while Koru runs. One agent conversation belongs
to one chat; once a chat has a message its agent cannot be swapped — start a
new chat instead. Deleting the chat ends the agent; if the agent could not be
stopped, the chat stays and says so, and you can delete it again. If the agent
had gone by the time you write again, Koru starts it fresh, hands it the
conversation so far, and tells you.

Before your first message, **+ → Work in a project** opens a folder picker for
where the agent works. A chat branched from this one keeps that folder. Once
the first message is sent the folder is fixed — start a new chat to work
somewhere else.

**Effort.** For a model that offers levels — OpenAI's, the Koru model's
thinking, an Ollama model — the chip reads the model and its effort
(*gpt-5.6 · Medium*). Open the chip and pick a level on the effort strip; the chat keeps that level and the next message uses
it. A coding agent's level is set the same way, on the strip at the foot
of its model picker. When there are more agents than the picker's rail can
show, use its chevrons to page through them; the remaining agents, including
Muse and Devin when available, stay reachable without enlarging the panel.

In Settings, the **Local agents** card lists the same agents; saving one makes
it the default for new chats.

## Finding a chat again

Every chat is kept, and **Chats** in the left column (`Alt+4`, the sparkle
icon right of Tasks) lists them all: chats you pinned first, under **Pinned**,
then the rest by their latest message, so a chat moves up when you send in it
and again when its reply arrives; changing a chat's model, privacy, folder or
tools doesn't move it. Each row says the chat's
title, who answered it — an agent by its name, and the model under it when you
picked one; the model for OpenAI and Ollama; *Qwen3 8B* for Koru — and how long
ago it last moved. A private chat wears the detective mark.

A chat's tab and its row show what the chat is doing: a turning ring while it
works, an amber dot when it is waiting for your answer, and a blue dot when a
reply arrived that you haven't seen; unread chats have bold titles until you
open them. Opening a chat with something new takes you to the first message
you haven't read, under a **NEW** line. Which chats you have seen is
remembered on this device only. Point at a row to show **⋯** (Rename…, Pin,
Delete) and the pin; click the pin to pin or
unpin the chat at once. In a chat, `Ctrl+Shift+↑` and `Ctrl+Shift+↓` (`⌘` on
macOS) move to the chat above or below in the list, as long as your message
box is empty.

In a chat, as in a document, `Alt+←` / `Alt+→` (`⌘[` / `⌘]` on a Mac) or
your mouse's Back and Forward buttons return to what you were looking at: the
chat you were in before, or the page you opened from a link in a reply. It
works while you're typing a message, and your message stays where you left
it; going back never stops a reply that is still being written.

**Chats belong to a profile.** A chat stays in the profile it was started in,
and the Chats list, Pinned, Recent chats and chat search show only the chats
of the profile you are in; switching profile switches the list. A chat reads
only that profile's workspaces, even if it was once given one from another
profile. A link to another profile's chat opens it in a window of that
profile. Chats from before profiles were kept apart were placed in the
profile of the workspace they last read, or in your first profile.

Click a row to open the chat as a tab; if a tab already shows it, that tab
comes forward. **New chat** at the top starts one. The list works from the
keyboard too: Up and Down move, Home and End jump to either end, Enter opens,
**Delete asks** before deleting, the Menu key or `Shift+F10` opens the row's
menu, and Escape hands the keyboard back. Right-click
a row, or click its **⋯**, for **Rename…**, **Pin** and **Delete chat**. If the chat's agent could not be
stopped, the chat stays and says so — delete it again.

**Rename a chat in its row**: choose **Rename…**, or press **F2** with the
pointer over the row (or the keyboard on it). A box replaces the title with
the title selected; type the new one and press Enter, or press Escape to keep
the old one. Clicking elsewhere keeps what you typed. An empty title is
refused and the box stays open. A tab showing the chat takes the new name
too, and the name never reaches the model.

In a chat tab, **Ctrl+Shift+E** (or the chat's own **Chats** button) opens the
list with that chat selected. A chat you start in a tab or in the Koru AI pane
appears in the list straight away.

### Mentioning a document with @

Type **@** at the start of a word in the chat's message box and pick a
document: it sits in your message as a chip, the same chip a page shows. The
list follows what you type, Up and Down move through it, Enter or Tab picks,
and Escape closes it and leaves what you typed. While the list is open, Enter
chooses rather than sends. Type `#` after a document's name to link one of its
headings. `@` inside a word — an email address — is just text.

The empty chat picker shows this window's recent documents, or the document
list when there are none. It opens above the composer and shows the current
search scope in its footer; **Ctrl+Space** widens it to all active workspaces and
keeps the query. A file selected through the chat's attachment menu is copied
into the chat before sending, so it remains available if the workspace file
moves.

Sent images, files, and folder references appear as one-line pills matching
the composer. Image pills open the in-app viewer; file pills open Koru's file
preview, where supported, with Save As available. A picture attached as a
local file reference also opens in the image viewer after sending.
Double-click a sent folder pill to open that folder in your file manager.

When you send, each document you mentioned goes with the message and stays
pinned to the chat, and your message shows its document icon and title as a
link; click it to open the document. Up to 16 documents go with one message;
Koru says so if you mention more. Everything else in the box is plain text: Shift+Enter or
Ctrl+J starts a new line, `#` and `-` at the start of a line stay characters,
and a paste of several lines goes in where the caret is.

## Answering an agent's approval request

An agent may offer one-time permission, remembered permission, rejection, or
several choices with different scopes. Read the offered label and choose the
specific option you want. Use Tab or Shift+Tab to move between choices, then
Enter or Space to answer. Scroll to read long details and labels. Escape
closes the review without granting permission.

**Always allow, when the agent has no such choice.** Some agents offer only
*Allow* and *Deny*, so they ask again on every call. Koru adds **Always
allow** beside *Allow* for them. Choose it and Koru answers that same
request (the same tool with the same wording, and for a command the same
command line) for you for the rest of the chat's agent session. A new chat,
or the agent restarting, asks again; nothing is saved. An agent that offers
its own remembered permission keeps its own choice, and Koru adds nothing.

If the details are too large to review safely, granting choices are disabled;
you can still reject. An older connection shows its two original answers.
If those answers cannot describe the agent's offer, the request expires and
the turn stops instead of choosing a remembered permission for you. If the
agent offers no supported choice, the turn also stops. Koru explains that the
approval cannot be answered: update Koru or the agent, then try again.

## Retired agent choices

Gemini is no longer offered as an agent terminal or in **Delegate**. Older
run history is preserved. Antigravity opens as a tab and answers in a chat,
but is not a delegation choice.
