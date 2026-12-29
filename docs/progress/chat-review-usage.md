# Reviewing a temporary answer

Open Documents and send `/compare`. Check the two original clauses in the comparison table. The app gets both texts from the selected sample. The model supplies only the answer. Last answer lets the reviewer mark Helpful, Citation needs checking or Incomplete. A new completed answer clears that mark. Nothing sends feedback or a transcript to a collector.

Enter a word in Question and select Find in sample. The server checks the current session, Chat grant, thread, revision and selected source. It performs a literal case-insensitive search of the selected sample, accepts up to 128 UTF-8 bytes and returns at most ten passage links. The search uses no provider. The text stays in the composer so the reviewer can edit or clear it before sending.

Temporary usage shows the thread's reserved sends, prepared message bytes including history, accepted answer bytes and sample searches. A cancelled attempt can consume a reservation. An identical send retry consumes none. These counts expire with the thread. They cannot be used as provider token counts or invoices. There is no paid route, spend reservation, persistent activity log or cross-model comparison in this pilot.

The Settings page and its administrator-only test are part of the ordinary app. The conversation, search and feedback controls require the isolated build described in [the pilot guide](chat-pilot.md). Leave external calls, real records and durable saves disabled during evaluation.

When the last accepted answer includes a provider usage report, the panel
shows its input and output token counts separately. An absent report stays
unknown. Starting another send clears the earlier report. These temporary
figures exclude failed and refused answers and cannot establish total cost.
