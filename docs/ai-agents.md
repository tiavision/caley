# AI Agents (MCP)

AI assistants that speak MCP (the Model Context Protocol) can read and add to what you allow them. Settings → AI agents shows the address to give to one, `https://<your Caley>/mcp`; for Claude Code:

```bash
claude mcp add --transport http caley https://calendar.example.com/mcp
```

The agent opens a page of Caley where you, signed in as always, choose what it may reach: all or some of your wikis, calendars, task lists and mail accounts, your contacts, and where it may add pages, events, tasks or drafts. It never changes, sends or deletes anything. You can change or end this in the settings, and for one wiki, also one made later, in the menu under its name ("AI agents…"), without connecting the agent again; a connection that is not used for 90 days ends by itself.

- An agent adds events and tasks only to calendars and lists that nobody else has, and events without guests, so what it has read stays with you. An agent that reads more than wikis (mail, calendars, task lists or contacts) adds pages only to your own wiki, unless you allow it for a shared wiki on purpose: everyone in that wiki sees what it adds, and an agent tricked by a mail could put something private there. Caley learns from the CalDAV server which calendars are shared (their owner, their invitations); a server that says nothing of it leaves that to you when you allow adding.
- Of your mail an agent reads the accounts you choose, as far back as you say (30 days unless you change it) and, if you like, only what comes from your contacts. Spam, rejected mail, trash and encrypted mail it never gets, whatever you choose; Caley tells these folders by what the mail server says they are for and by their names. After an update an account's mail can be read once it has been synced. An agent saves drafts, you send them; look at who a draft is to first, since a mail can ask for answers to go to somebody else than its sender.
- Anybody can send you a mail written to trick an agent. Caley gives it the text you would see and leaves out what is hidden in a mail as far as it recognises it, but it cannot control what the agent does with what it reads, or with its other tools. Allow only what it needs.
- One connection may add at most 200 things in 24 hours.
- Settings → AI agents → Activity shows what each agent opened, searched and added in the last 30 days, without the words it searched for.
- Give the agent the address you open Caley at yourself. The addresses it is sent to are built from the request, as for OIDC (`TRUSTED_PROXIES`).
- Agents are not registered: each names a web address where it describes itself, for Claude `claude.ai`, which Caley fetches when you connect it. The server needs access to it.
- An agent on your computer reaches Caley as your browser does. One that runs elsewhere, such as Claude on the web, needs Caley to be reachable from the internet. If your proxy asks for a sign-in of its own, except the paths the agent calls itself, which Caley protects with the agent's tokens; the page where you approve it (`/connect/`) stays behind the proxy's sign-in. [Deployment](deployment.md#a-proxy-with-a-sign-in-of-its-own) lists the paths.
