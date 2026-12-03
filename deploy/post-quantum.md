# Post-quantum transport

The release workflow uses one OpenSSH connection for preparation and activation.
It prefers ML-KEM/X25519 when available and can negotiate sntrup761/X25519 with
earlier OpenSSH servers. The job summary records what was negotiated. After
verifying the host policy in staging, set the GitHub repository variable
STANDINGS_REQUIRE_PQ_SSH to true to require hybrid key exchange. Remove the
variable to restore classical compatibility.

The Rust runtime prefers X25519MLKEM768 for outbound TLS through its
AWS-LC rustls provider. SQLx selects the same provider for PostgreSQL TLS.
Verify negotiated groups against each actual service endpoint.

Verify results.apda.online at its public edge and any TLS origin. Track
outbound API, PostgreSQL and SMTP negotiation separately, alongside certificate
and SSH authentication key inventory. Use the
[APDA rollout and verification procedure](https://github.com/APDA-Tech-Committee/.github/blob/main/security/post-quantum-migration.md).
