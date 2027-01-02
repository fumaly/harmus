#compdef harmus
_harmus() {
    local -a commands
    commands=(
        'ask:one-shot agent request'
        'doctor:environment and self-test report'
        'update:check for, install, or roll back a release'
        'version:print the version'
        'models:list providers and models'
        'config:show or edit configuration'
        'init:write a starter AGENTS.md'
        'plugins:list or inspect plugins'
        'tasks:show the task graph'
        'skills:list skills and usage'
        'memory:inspect project memory'
        'context:list loaded context files'
        'tui:start the terminal interface'
        'connect:pair with the web app at app.harmus.sh'
    )
    _arguments -C \
        '1: :->command' \
        '*:: :->args'
    case $state in
        command) _describe 'command' commands ;;
        args)
            case $words[1] in
                connect)
                    _arguments \
                        '--port[listen on this port]:port:' \
                        '--lan[listen on all interfaces]' \
                        '--local[open the copy served from this machine]' \
                        '--no-open[print the link without opening a browser]' \
                        '--json[print one JSON object]' \
                        '--cwd[project directory]:directory:_files -/' \
                        '--help[show help]'
                    ;;
                update)
                    _arguments \
                        '--check[only check for a newer release]' \
                        '--yes[install the update]' \
                        '--status[report from the local cache]' \
                        '--rollback[restore the previous binaries]' \
                        '--version[target one release]:version:' \
                        '--channel[release channel]:channel:(stable preview)' \
                        '--json[machine-readable output]'
                    ;;
            esac
            ;;
    esac
}
_harmus "$@"
