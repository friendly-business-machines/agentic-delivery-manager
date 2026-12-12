from adm import agent, command, fork, join, route


def checks():
    nodes = [
        fork("checks", ["test", "review"], "checked"),
        command("test", ["cargo", "test"], context="task"),
        agent("review", "reviewer", ["approved", "needs_changes"], context="task"),
        join("checked", "checks", "assess"),
    ]
    routes = [
        route("test", "exited_zero", "checked"),
        route("test", "exited_nonzero", "checked"),
        route("test", "launch_error", "checked"),
        route("review", "approved", "checked"),
        route("review", "needs_changes", "checked"),
    ]
    return nodes, routes
