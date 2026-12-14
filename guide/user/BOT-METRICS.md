# Bot metrics on Windows

Open **Bots → … → Metrics** at the top of the menu to see usage for the current workspace. For one Bot, open **…** on its row or right-click it and choose **Metrics** below **Settings**. To include archived Bots in the sidebar, turn on **Show archived** in the Bots menu. A checkmark shows when it’s on.

Choose **View metrics** on a conversation or assignment, or the activity icon in a Room, to see everyone’s share of that conversation. These actions reuse the same tab. Check **Filters** under the Metrics heading to see the current selection. Select the chip to return to all Bots.

A conversation with five Bots might have spent 100,000 tokens. If CTO spent 25,000 of those and another 60,000 in a separate chat, this conversation shows 25,000 for CTO. Opening CTO’s own metrics includes both chats. Select a surviving Bot row to open that Bot.

While the tab is open, Metrics remembers the report and scroll position for each date range you visit. Returning to the tab checks workspace access and whether the data has changed. **Refresh** clears the saved reports and reloads the current range. Changing the workspace or scope also clears them.

## What the counters mean

In the Windows cloud preview, a blue cloud beside a Bot’s name shows
where it runs now. Moving it local removes the icon. The icon applies
to the Bot, even when the selected period includes older work.

- **24h** rolls with the clock. **7d** and **30d** include today and follow local calendar days. **All** groups long histories into larger intervals. Turn consumption belongs to the time work started.
- **Live status** describes current work. The running count can appear while the rest of the report loads. A Bot that is still working counts as running. Its turn enters the settled totals when it answers, stops or fails. A failed attempt waiting for Retry counts as settled. A pending question alone does not settle a turn. Device slots are shared across workspaces.
- **Tokens** include only reported usage. Some providers include cached input in their input count. Others report it separately. The total counts it once either way. Reasoning is part of output. Unsplit amounts indicate that the provider did not supply a reliable breakdown. Coverage tells you how many turns contributed measurements.
- **Active time** adds measured turn durations. Concurrent Bots can accumulate more time than the elapsed time on the clock. Average time divides by measured turns. Last context shows the latest reported sample in the range.
- **Pages** counts recorded page outputs. Tool time adds measured calls, including overlapping calls. These numbers describe work and token consumption. They do not estimate a bill.

## Routines, work sources and tools

For a cloud Routine in the Windows preview, open its result while the Bot’s
computer is connected. New successful runs can show active time, tool calls,
durations and request or result sizes even when the provider omits token
counts. Missing usage leaves the cost unknown. Earlier results keep their
original measurements. An interrupted or failed preview run can appear as
stopped with a cancelled occurrence and incomplete usage.

The guest keeps the history. Reopening Koru reads it again from the connected
computer. The desktop has no permanent copy yet, and workspace totals still
cover local work only.

Choose **View metrics** on a Routine’s details or result card. You can also expand the duration on a result to see that run’s measurements and choose **View more details**. Both links open Metrics filtered to the Routine across the selected date range. The summary omits counters the agent did not report. For runs with little timing data it shows start and finish times in UTC when available.

Select a Routine row to open its conversation. The Bot’s main chat stays open. Ordinary conversation filters hide the Routine table.

Runs are counted on their occurrence date. Each has one outcome, and manual runs are also marked separately. A missed run can have no turn, and multiple firings can share one turn. Sources count settled turns. The tools panel shows measured time and successful calls out of recorded calls for each category. Calls without timing are listed separately.

Expand a tool category to see service totals. Each service starts collapsed. Select its row to see the time, call count and failures for each operation. You can expand several services to compare them. Closing the category collapses its services.

**Other** includes calls the provider did not classify. For example, a Treg call can appear under **Other** with the operation `call`. Metrics shows the recorded operation name without its arguments, so the specific request behind a generic operation may be unavailable.

Each category lists up to 64 operations by total time. **Unknown** includes the remaining calls, calls without a recognizable tool name and calls from permanently deleted work.

### Comparing tool usage

**≈ tokens/call** estimates the average share of model usage for each service and operation. Koru divides each turn’s reported tokens equally among all its tool calls, including failed calls and calls without timing. For example, a turn with 12,000 tokens and three calls contributes 4,000 tokens to each call. If two calls used the same service, each contributes a sample to that service’s average.

These estimates include shared context, reasoning and the final answer. **Cache reads** shows the estimated portion read from cache when the provider gives a complete breakdown. Providers can charge different rates for cache reads, new input and output. The estimates cannot tell you how much a particular call added to the bill or what an external service charged.

**Avg request** and **Avg result** measure the size of the text the provider adapter receives before shortening it for display. Use them to spot operations that send large requests or bring long results into the conversation. Sizes are available for new calls where the adapter reports text. Metrics records byte counts without storing the text in the report.

Each average uses only calls with that measurement. For example, **(8/10)** means eight of ten calls contributed. Missing measurements are omitted. Historical calls can still show token estimates. Permanent deletion removes the size and operation breakdown while retaining the category’s share of reported tokens.

## Providers and accounts

In **Providers & account quotas**, choose an account to narrow a provider card. **All** restores the provider total. **System default** means the provider used its own login. The switcher changes the report only.

**Bots assigned now** follows current account settings. **Bots active in period** counts Bots with recorded work on that account. A Bot that switched can appear on two accounts in the same period. Each turn stays on the account it started with. Removing a login leaves historical consumption in place. Its name and live quota may no longer be available.

The quota bars show the percentage remaining across the whole account, including work outside this workspace. The date filter applies to consumption. A missing or expired quota reading is unavailable. **Unknown account** groups turns without a recorded launch account once, with no quota bar.

## Trash and privacy

Archived and trashed Bots appear in an inactive subtotal. Deleting a Bot forever moves its contribution into a permanent deletion subtotal. Deleting a conversation removes its filter, while its usage still contributes to the workspace and surviving Bots. The local engine keeps measurements and launch identity without the deleted names, messages or raw tool labels. It cannot restore statistics for work purged before this feature was installed.
