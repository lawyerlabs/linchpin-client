# Sign: quick work no longer stops with "disconnected"

- The app takes a new `linchpin:sign:staff` token for each Sign request. After 32 requests in 5 minutes, Auth refused the next one, and Sign showed "disconnected" for up to 5 minutes. Auth now ends the oldest of the 32 live tokens of that session, as it does for Share and the page checks.
- The limit of 32 live tokens, the 5-minute lifetime and every check of a token are unchanged.
- A Send that loses its token during the request does not send again. The status check and the background check get its result.
- Found on staging: three signing requests in a short time reached the limit.
- Not changed: the Draft staff audience and the administrator audiences still refuse the 33rd live token.
