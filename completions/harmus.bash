# bash completion for harmus
_harmus() {
    local cur prev commands
    COMPREPLY=()
    cur="${COMP_WORDS[COMP_CWORD]}"
    prev="${COMP_WORDS[COMP_CWORD-1]}"
    commands="ask doctor update version models config init plugins tasks skills memory context tui connect help"
    case "$prev" in
        --model|-m|--provider) return 0 ;;
        connect)
            COMPREPLY=( $(compgen -W "--port --lan --local --no-open --json --cwd --help" -- "$cur") )
            return 0 ;;
        update)
            COMPREPLY=( $(compgen -W "--check --yes --version --channel --rollback --status --json --force" -- "$cur") )
            return 0 ;;
        --channel) COMPREPLY=( $(compgen -W "stable preview" -- "$cur") ); return 0 ;;
    esac
    if [[ "$cur" == -* ]]; then
        COMPREPLY=( $(compgen -W "--model --cwd --json --help --version" -- "$cur") )
        return 0
    fi
    COMPREPLY=( $(compgen -W "$commands" -- "$cur") )
}
complete -F _harmus harmus
