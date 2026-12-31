# Free Search coverage (lawyerlabs/linchpin-ops#272)

Search uses the existing Sign draft and filed-record list operations, including their admission and disclosure checks and owner filtering. It searches the names of available application pages and the titles of Sign drafts and filed records; when Capture is enabled it also searches the person's transcripts. It does not query Share or maintain a shared index. The Search page describes these limits.

Synthetic integration coverage exercises searches without a plan or licence, own and other users' Sign records, page names, denied Sign admission and disclosure, and confirms Search does not call the configured Share service. This is not a deployed free-installation or encrypted-Share end-to-end qualification. The signed candidate and production release gates remain with lawyerlabs/linchpin-ops#269 and lawyerlabs/linchpin-ops#275.
