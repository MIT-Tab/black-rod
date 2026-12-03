# Post-quantum transport

The release workflow uses one OpenSSH connection for preparation and activation.
The workflow verifies the OpenSSH portable release against its published SHA-256
checksum before building the client. It uses the GitHub Actions secret
`SSH_KEY_PQ` and requires ML-DSA-44/Ed25519 user authentication and
ML-KEM/X25519 key exchange. The job summary records the key exchange.

Standings runs the portable build as `apda-openssh.service`. Upgrade the client
and production server to patched supported releases together. Stage the server
on loopback, verify new operator and CI authentication, and keep the existing
port 22 listener available until the replacement is ready. The fingerprint in
the workflow covers the server's existing host identity.

The Rust runtime prefers X25519MLKEM768 for outbound TLS through its
AWS-LC rustls provider. SQLx selects the same provider for PostgreSQL TLS.
Verify negotiated groups against each actual service endpoint.

Verify results.apda.online at its public edge and any TLS origin. Track
outbound API, PostgreSQL and SMTP negotiation separately, alongside certificate
and SSH authentication key inventory. Use the
[APDA rollout and verification procedure](https://github.com/APDA-Tech-Committee/.github/blob/main/security/post-quantum-migration.md).
