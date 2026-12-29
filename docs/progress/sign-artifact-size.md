# Sign: file signed PDFs larger than 64 KiB

- The app can now download each completed file (signed PDF, certificate, audit log) up to the 16 MiB limit of the contract. Before, it used the 64 KiB limit of the small JSON replies. A larger file stopped the filing with `TooLarge` at each poll, so there was no filed record and no completed copy.
- A request that waits for this reason files itself at the next poll after the update.
- The JSON replies of the Sign service keep the 64 KiB limit.
