# Release signing (minisign)

SHA256SUMS.txt in the same GitHub release only proves the download
matches that release; it does not protect against a compromised
GitHub account. Plan: sign SHA256SUMS.txt with minisign and embed
the public key in the app; the updater refuses installers whose
signature does not verify.

## What is needed from the maintainer (not done yet)
1. Generate a keypair OFFLINE (never commit the private key):
   `minisign -G -p adistudio.pub -s adistudio.key`
   Store `adistudio.key` + password in a password manager / offline.
2. Put the public key line into `UPDATE_PUBKEY` in `src/update.rs`
   (empty today = SHA256-only, updater warns in the release notes).
3. Per release: `minisign -S -s adistudio.key -m SHA256SUMS.txt`
   and upload `SHA256SUMS.txt.minisig` with the other assets.

Until step 1-2 are done by Ximena/parent, releases are SHA256-only.
Do not generate or commit a private key from the build server.
