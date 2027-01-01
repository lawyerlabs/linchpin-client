# Sign plan quota compatibility

The Sign plan client accepts both five- and ten-send Free and Expired
snapshots. Remaining must equal the advertised limit minus used, with a
minimum of zero. The client retains the existing validation for active
paid plans and Share.

Upgrade clients that read the Sign plan before rolling out the server's
ten-send allowance. Older clients reject the ten-send Free and Expired
snapshots as invalid. Updated clients can read either server version,
including after a server rollback.
