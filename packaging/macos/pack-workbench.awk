# Keep the source page usable on its own. The app loads one generated document.
BEGIN {
    styleFiles[1] = "studio.css"
    styleFiles[2] = "connection.css"
    scriptFiles[1] = "connection.js"
    scriptFiles[2] = "relationships.js"
    scriptFiles[3] = "dialects.js"
    scriptFiles[4] = "native-data.js"
    scriptFiles[5] = "studio.js"
}

function emitAsset(name, closing,    file, line, status) {
    file = workbench "/" name
    while ((status = (getline line < file)) > 0) {
        if (index(tolower(line), "</" closing)) {
            print "Unsafe closing tag in workbench asset: " name > "/dev/stderr"
            failed = 1
            exit 1
        }
        print line
    }
    if (status < 0) {
        print "Missing workbench asset: " name > "/dev/stderr"
        failed = 1
        exit 1
    }
    close(file)
}

{
    line = $0
    for (i = 1; i <= 2; i++) {
        tag = "<link rel=\"stylesheet\" href=\"" styleFiles[i] "\">"
        if ((position = index(line, tag)) > 0) {
            print substr(line, 1, position - 1) "<style>"
            emitAsset(styleFiles[i], "style")
            print "</style>"
            line = substr(line, position + length(tag))
            styleCount++
        }
    }
    for (i = 1; i <= 5; i++) {
        tag = "<script src=\"" scriptFiles[i] "\" defer></script>"
        if ((position = index(line, tag)) > 0) {
            line = substr(line, 1, position - 1) substr(line, position + length(tag))
            scriptCount++
        }
    }
    if ((position = index(line, "</body>")) > 0) {
        print substr(line, 1, position - 1)
        for (i = 1; i <= 5; i++) {
            print "<script>"
            emitAsset(scriptFiles[i], "script")
            print "</script>"
        }
        line = substr(line, position)
        bodyCount++
    }
    print line
}

END {
    if (!failed && (styleCount != 2 || scriptCount != 5 || bodyCount != 1)) {
        print "Unexpected workbench stylesheet or script layout." > "/dev/stderr"
        exit 1
    }
}
