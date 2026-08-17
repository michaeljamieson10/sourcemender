# Security

Do not commit credentials. SourceMender reads Bright Data and optional model
credentials only from environment variables and redacts recognized values
before evidence is persisted.

Set `SOURCEMENDER_REMOTE_EFFECTS=deny` to prevent every live Bright Data read or
mutation while retaining the offline fixture workflow.

Please report security issues privately to the repository owner rather than
opening a public issue.
