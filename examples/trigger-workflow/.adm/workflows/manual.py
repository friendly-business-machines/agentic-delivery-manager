from adm import workflow, terminal, manual_trigger

workflow("manual", "done", [terminal("done", "Manual example", "succeeded")], [],
         triggers=[manual_trigger("operator")])
