# Job history

**Window › Job History** lists the runs agents made with Sigil Edit's
window closed, the newest first: when the run started, the agent's name,
what it did, how many files it wrote, and *Completed* or why it failed. It
says *No jobs yet* when there are none. The web build has no job history.

![Window › Job History, with one agent run](images/job-history.png)

**Report** opens the run's report, which holds its dry runs, its change log
and any edit or write that was refused. Each run is kept in its own folder,
`jobs/<start time>/`, in Sigil Edit's data folder (see
[Troubleshooting](#troubleshooting)). Sigil Edit never deletes one: delete
the folder to remove a run.
