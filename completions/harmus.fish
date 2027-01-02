# fish completion for harmus
complete -c harmus -f
complete -c harmus -n "not __fish_seen_subcommand_from ask doctor update version models config init plugins tasks skills memory context tui connect" -a ask -d "one-shot agent request"
complete -c harmus -n "not __fish_seen_subcommand_from ask doctor update version models config init plugins tasks skills memory context tui" -a doctor -d "environment and self-test report"
complete -c harmus -n "not __fish_seen_subcommand_from ask doctor update version models config init plugins tasks skills memory context tui" -a update -d "check for, install, or roll back a release"
complete -c harmus -n "not __fish_seen_subcommand_from ask doctor update version models config init plugins tasks skills memory context tui" -a version -d "print the version"
complete -c harmus -n "not __fish_seen_subcommand_from ask doctor update version models config init plugins tasks skills memory context tui" -a models -d "list providers and models"
complete -c harmus -n "not __fish_seen_subcommand_from ask doctor update version models config init plugins tasks skills memory context tui" -a config -d "show or edit configuration"
complete -c harmus -n "not __fish_seen_subcommand_from ask doctor update version models config init plugins tasks skills memory context tui" -a init -d "write a starter AGENTS.md"
complete -c harmus -n "not __fish_seen_subcommand_from ask doctor update version models config init plugins tasks skills memory context tui" -a plugins -d "list or inspect plugins"
complete -c harmus -n "not __fish_seen_subcommand_from ask doctor update version models config init plugins tasks skills memory context tui" -a tasks -d "show the task graph"
complete -c harmus -n "not __fish_seen_subcommand_from ask doctor update version models config init plugins tasks skills memory context tui" -a skills -d "list skills and usage"
complete -c harmus -n "not __fish_seen_subcommand_from ask doctor update version models config init plugins tasks skills memory context tui" -a memory -d "inspect project memory"
complete -c harmus -n "not __fish_seen_subcommand_from ask doctor update version config models plugins tasks skills memory context tui" -a context -d "list loaded context files"
complete -c harmus -n "not __fish_seen_subcommand_from ask doctor version models config init plugins tasks skills memory context tui" -a tui -d "start the terminal interface"
complete -c harmus -n "__fish_seen_subcommand_from update" -l check -d "only check for a newer release"
complete -c harmus -n "__fish_seen_subcommand_from update" -l yes -d "install the update"
complete -c harmus -n "__fish_seen_subcommand_from update" -l status -d "report from the local cache"
complete -c harmus -n "__fish_seen_subcommand_from update" -l rollback -d "restore the previous binaries"
complete -c harmus -n "__fish_seen_subcommand_from update" -l json -d "machine-readable output"

complete -c harmus -f -a connect -d "pair with the web app at app.harmus.sh"
complete -c harmus -n "__fish_seen_subcommand_from connect" -l port -l lan -l local -l no-open -l json -l cwd -l help
