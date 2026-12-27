# Sign: save the Send snapshot

- Send now saves the snapshot that the background poller needs, before the request goes to the service. Before, only tests saved it. So no real request was followed: no filed record, no completed copy, no invitation for a later signer and no notice for a declined or expired request.
- The poller logs a warning and counts an error when a snapshot is missing. It no longer skips the request silently. A request sent by an older build stays in that state.
- The poller matches signers by signing order and normalized mailbox, not by the order and letter case of the reply.
- A request is locked after the service accepts it. A filed record has the ID of its request, so a second Send could overwrite the record.
- The snapshot has the document title. Filed records, completed copies and owner notices use it, not the invitation subject.
- The Drafts list and the Sign page show the state after acceptance.
- Known limit: Auth gives the app only the profile of the signed-in person. When a colleague sends for the owner, the copies and notices go to the colleague. The filed record still belongs to the owner.
