# Security and trust boundaries

SQL Time Machine is an offline comparison tool. It reads saved EXPLAIN JSON, validates input and emits reports; it does not execute SQL or open database connections. Do not supply raw production plans to a public issue or untrusted service. They can contain identifying SQL literals, schema names and sensitive statistics. Redacted reports reduce identifiers, not all sensitivity.

Use independently captured plans, reviewed budgets and verified release archives. A passing result is not proof of safe execution. Dependencies are locked; CI tests native builds, the browser engine and real PostgreSQL plans. No independent penetration-test certification is asserted.

If reporting a suspected vulnerability, use GitHub's private vulnerability reporting facility if available; otherwise request a private reporting channel without posting exploit material or customer data publicly.
