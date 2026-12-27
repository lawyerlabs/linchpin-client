# External Plugins: quick lookups no longer stop with "Auth cannot be reached"

- One plugin lookup takes about three `linchpin:plugins:staff` tokens. After 32 tokens in 5 minutes, Auth refused the next one, and the plugin page said "Auth cannot be reached". Auth now ends the oldest of the 32 live tokens of that session, as it does for Share, Sign and the page checks.
- The limit of 32 live tokens, the 5-minute lifetime and every check of a token are unchanged.
- Not changed: the Draft staff audience and the administrator audiences still refuse the 33rd live token.
