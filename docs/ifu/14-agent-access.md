# Agent access (MCP)

An AI agent, such as a coding or chat assistant that speaks the Model
Context Protocol (MCP), can read and edit the open files through Sigil Edit,
on the desktop only. It is off until you turn it on.

![Tools › Agent Access (MCP)…](images/agent-access.png)

## Turning it on

1. Choose **Tools › Agent Access (MCP)…** and turn agent access on.
2. Add the **agent folders**: every file an agent opens or writes must be
   inside them. They limit agents only, never you.
3. Set the **output folder** where an agent's copies go.
4. In the agent's MCP client, add a stdio server whose command is
   `sigiledit-mcp`, with no arguments. It is a small program of its own,
   which passes the agent's messages to Sigil Edit; put it beside the
   `sigiledit` program.

Sigil Edit listens only on a local connection that your own user account
alone can open, never on a network port. The status bar shows *Agent: off*,
*Agent: on* or *Agent: connected*.

## What an agent can do

The first time an agent connects, *Allow an agent to connect?* asks you.
Tag values the agent reads are sent to its model provider, so read that
prompt before you choose **Allow**. **Deny** or Esc refuses it.

- **Read:** the patient tree, the tags of each file, summaries of RT
  objects, references and compliance. Identifying values, those PS3.15
  lists, and every private element come back as `[masked]`, unless you tick
  *Show unmasked patient data for this session* and confirm. That choice
  ends when Sigil Edit quits.
- **Edit:** the same edits you can make, with the same checks. Each is a
  pending edit marked **AGENT** with the tool's name, in Pending changes and
  in the change log, and undone like your own.
- **Save:** an agent can only ask. *Agent asks to save* names the agent, the
  edits and where they go; nothing is written until you choose **Approve
  save**.

When agent access is on and the app is closed, an agent can start Sigil Edit
without a window. Such a run is limited: only agents you allowed before may
connect, it never saves in place, and it writes copies only into the output
folder. Each run is recorded in [Job history](#job-history).
