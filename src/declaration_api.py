"""Pure declarations. These functions never perform delivery actions."""

def workflow(id, entry, nodes, routes, max_runtime_seconds=None,
             count_human_wait=False, on_runtime_limit=None):
    return {"id": id, "entry": entry, "nodes": nodes, "routes": routes,
            "max_runtime_seconds": max_runtime_seconds,
            "count_human_wait": count_human_wait,
            "on_runtime_limit": on_runtime_limit}

def agent(id, agent, outcomes, context="proposal", session="fresh"):
    return {"kind": "agent", "id": id, "agent": agent, "outcomes": outcomes,
            "context": context, "session": session}

def command(id, argv, context="proposal"):
    return {"kind": "command", "id": id, "argv": argv, "context": context}

def issue(id, tracker, operation, target=None, arguments=None,
          request_file=None, result_file=None, context="proposal"):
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
