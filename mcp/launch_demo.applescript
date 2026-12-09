on run
    set bundlePath to POSIX path of (path to me)
    set timerPath to bundlePath & "Contents/MacOS/LiveSplitOne"
    set dataPath to (POSIX path of (path to home folder)) & "Library/Application Support/LiveSplit MCP Demo/"
    set routePath to dataPath & "Demo route.lss"
    set logPath to dataPath & "launch.log"
    set bundledRoute to bundlePath & "Contents/Resources/Demo route.lss"
    set userConfig to (POSIX path of (path to home folder)) & "Library/Application Support/org.LiveSplit.LiveSplit-One"
    set profileText to "(version 1)(allow default)(deny file-read* file-write* (subpath \"" & userConfig & "\") (subpath \"/var/root/Library/Application Support/org.LiveSplit.LiveSplit-One\") (subpath \"/private/var/root/Library/Application Support/org.LiveSplit.LiveSplit-One\"))"
    try
        do shell script "/usr/bin/nc -z 127.0.0.1 16835"
        display alert "The MCP demo is already open" message "Use the existing demo window or close it before opening another."
        return
    end try
    try
        do shell script "/bin/mkdir -p " & quoted form of dataPath & "; if ! /bin/test -e " & quoted form of routePath & "; then /bin/cp " & quoted form of bundledRoute & " " & quoted form of routePath & "; fi"
        do shell script "/usr/bin/sandbox-exec -p " & quoted form of profileText & " " & quoted form of timerPath & " " & quoted form of routePath & " --server-port 16835 --defer-autosplitter >" & quoted form of logPath & " 2>&1 &" with administrator privileges
    on error messageText number errorNumber
        if errorNumber is not -128 then
            display alert "LiveSplit MCP Demo could not open" message messageText
        end if
    end try
end run
