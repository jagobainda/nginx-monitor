# ADR-0007: HTTP safety

## Status

Accepted

## Context

The answer comes from a server that may be wrong, slow or hostile, and the URL
typed by the user is shown on screen.

## Decision

- Only `http://` URLs are accepted. A URL with credentials is rejected at
  startup with a message that does not repeat it. The query is not shown.
- Redirects are not followed and proxies from the environment are ignored.
- A request has a global deadline, and a body over 4 KiB is an error.
- Messages on screen are written by the program: the status code or a fixed
  text, never text received from the server.

## Alternatives

- **Hiding the credentials**: they would still be visible in the process list.
- **Filtering escape sequences out of remote text**: not showing it is simpler.

## Consequences

Endpoints behind basic authentication or HTTPS cannot be monitored.
