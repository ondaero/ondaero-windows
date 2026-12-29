# Giving a task to Claude Code or Codex

On a task in the Tasks window: **Give to Claude Code or Codex**. The assistant in the island opens the same dialog ("give the order
button task to Codex"); it starts nothing itself.

1. Pick the agent and the project's folder. The folder is remembered for the list. A whole disk or your own user folder is refused.
2. Read what it will be told: the title, the description and the steps. Comments, files and people are not told.
3. **Start** opens the agent in a window of its own, in that folder, with your own sign-in. The task goes to "In progress" if its board has
   that column.
4. What it may not do by itself it asks in its window, and on the island if its alerts are on. Ondaero gives it no rights and answers nothing for you.
5. When it says it is done, the island tells which task it was. Its last words are on the task; **Add to comments** puts them there for everybody
   and moves the task to "Review". It is never marked done by itself.
6. **Continue** opens the same conversation again.

## How it is kept together

- A run has an id, given to the program in `ONDAERO_RUN` (a program that does not pass it on to its hooks is known by its process). Ondaero's hook (`Stop`), run by the agent, writes its last words to
  `%LOCALAPPDATA%\Ondaero\handoffs\<id>.said.json`; so they are there even if Ondaero was closed. `runs.json` beside it ties the run, the task, the
  folder and the conversation. Both are only on this computer and go after 30 days.
- One task has one run. A second press starts nothing, and two agents are not started in one folder.
- A later run takes the place of the one before; what the older one says after that is dropped.
- The first conversation of a run is the only one heard: an agent started inside it does not speak for it.
- Words that look like the usual keys and tokens are left out. It is a net, not a promise: read before you add them to a shared task.

## What it does not do

- It needs the program itself (`claude` or `codex` in a terminal). The desktop apps alone are not enough, and then the line is not shown.
- Without Ondaero's alerts for the agent (Settings, AI agents) its window works, but Ondaero does not hear that it is done. In Codex `/hooks` has to be
  opened once to allow them.
- Tasks kept only on this computer, without a hub, cannot be given.
- Web, Android and Linux do not start agents. There the task and its comments show the result.
- An agent has no "connected agent" mark on the task from this. One connected to Ondaero over MCP may take the task there itself.
