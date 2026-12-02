#!/bin/sh
set -eu
exec "$(dirname "$0")/启动渲染引擎.command" --live "$@"
