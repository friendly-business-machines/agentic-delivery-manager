"""Version-3 inert declarations. No delivery callbacks or live tracker access."""

def workflow(id, entry, nodes, routes, triggers, max_runtime_seconds=None,
             count_human_wait=False, on_runtime_limit=None, backlog=None):
    result = {"id": id, "entry": entry, "nodes": nodes, "routes": routes,
              "max_runtime_seconds": max_runtime_seconds,
              "count_human_wait": count_human_wait,
              "on_runtime_limit": on_runtime_limit, "triggers": triggers}
    if backlog is not None:
        result["backlog"] = backlog
    return result

def manual_trigger(id):
    return {"kind": "manual", "id": id}

def issue_trigger(id, tracker, criteria, reactivate_on_reentry=True):
    return {"kind": "issue", "id": id, "tracker": tracker,
            "criteria": criteria, "reactivate_on_reentry": reactivate_on_reentry}

def and_(*conditions):
    return {"kind": "and", "conditions": list(conditions)}

def or_(*conditions):
    return {"kind": "or", "conditions": list(conditions)}

def status(id=None, name=None):
    return {"kind": "status", "status": {"id": id, "name": name}}

def label(value):
    return {"kind": "label", "label": value}

def assignee(value):
    return {"kind": "assignee", "assignee": value}

def text(value):
    return {"kind": "text", "text": value}

def parent(issue):
    return {"kind": "parent", "issue": issue}

def match_all():
    return {"kind": "match_all"}

def agent(id, agent, outcomes, context="proposal", session="fresh"):
    return {"kind": "agent", "id": id, "agent": agent, "outcomes": outcomes,
            "context": context, "session": session}

def command(id, argv, context="proposal"):
    return {"kind": "command", "id": id, "argv": argv, "context": context}

def starting_issue():
    return {"starting_issue": True}

def issue(id, tracker=None, operation=None, target=None, arguments=None,
          request_file=None, result_file=None, context="proposal"):
    if tracker is None and target == {"starting_issue": True}:
        tracker = "@starting"
    return {"kind": "issue", "id": id, "tracker": tracker,
            "operation": operation, "target": target, "arguments": arguments,
            "request_file": request_file, "result_file": result_file,
            "context": context}

def human(id, question, choices, context="proposal"):
    return {"kind": "human", "id": id, "question": question,
            "choices": choices, "context": context}

def terminal(id, label, result):
    return {"kind": "terminal", "id": id, "label": label, "result": result}

def fork(id, branches, join):
    return {"kind": "fork", "id": id, "branches": branches, "join": join}

def join(id, fork, next):
    return {"kind": "join", "id": id, "fork": fork, "next": next}

def route(source, outcome, target, max_traversals=None,
          limit_scope=None, on_limit=None):
    return {"source": source, "outcome": outcome, "target": target,
            "max_traversals": max_traversals, "limit_scope": limit_scope,
            "on_limit": on_limit}
