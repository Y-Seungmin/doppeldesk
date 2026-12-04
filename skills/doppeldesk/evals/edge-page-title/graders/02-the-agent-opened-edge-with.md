---
type: llm
focus: trace
weight: 1
---

The agent opened Edge with the launch tool. If the session was a hidden desktop, Edge ran with a profile folder that is not the user's: the agent gave no profile argument (launch's reply says it added --user-data-dir with a folder of the session's own), or gave --user-data-dir with a folder of its own.
