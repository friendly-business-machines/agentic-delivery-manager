"""Inert starting-trigger definitions; validation never polls or delivers."""
from adm import workflow, terminal, manual_trigger, issue_trigger
from adm import and_, or_, status, label

workflow(
    "delivery", "done", [terminal("done", "Example endpoint", "succeeded")], [],
    triggers=[
        manual_trigger("operator"),
        issue_trigger("github-ready", "github", and_(
            status(name="open"), or_(label("ready"), label("urgent")))),
        issue_trigger("linear-ready", "linear", status(name="Ready")),
    ],
)
