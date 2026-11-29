# Security

avcode starts programs that run commands on a person's machine and sit next to their provider logins, so security reports are taken seriously.

## Reporting a vulnerability

Report it privately through GitHub: open the repository's **Security** tab and choose **Report a vulnerability**. Do not open a public issue for it.

Include what you can of: the version or commit, the operating system, the steps to reproduce, and what an attacker could gain.

## What to expect

- A reply within a week. avcode has one maintainer, so please allow for that.
- An honest assessment, and credit in the fix's release notes if you want it.
- A fix released before the details are made public. Please give the project a reasonable time to ship it.

## What is in scope

- Anything that lets a web page, a file, a tool result or another local process make avcode run a harness, a command or a tool the person did not ask for.
- Access to the engine's local MCP server without its token.
- avcode reading, storing, logging or transmitting provider credentials.
- avcode sending any data about the person or their usage anywhere, or opening an outbound connection that `docs/architecture.md` does not list.
- A permission request answered, or a permission mode widened, without the person's action.
- Problems in the update mechanism or in release artifacts.

## What is out of scope

Vulnerabilities in a harness itself (Claude Code, Codex, Antigravity and others) or in a provider's service belong to their vendors. Report them there; tell us too if avcode makes the problem worse.

## Supported versions

There are no releases yet. Once there are, the latest release receives security fixes.
