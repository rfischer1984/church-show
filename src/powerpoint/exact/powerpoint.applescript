on run argv
    set inputPath to item 1 of argv
    set inputFile to POSIX file inputPath as alias
    set outputFile to POSIX file (item 2 of argv)
    set includeHidden to item 3 of argv is "include"
    set hfsPath to inputFile as text
    if item 4 of argv is "cleanup" then
        if application id "com.microsoft.Powerpoint" is running then
            with timeout of 5 seconds
                set staged to my findCopy(inputPath, hfsPath)
                if staged is not missing value then
                    tell application id "com.microsoft.Powerpoint" to close staged saving no
                end if
            end timeout
        end if
        return ""
    end if

    with timeout of 100 seconds
        tell application id "com.microsoft.Powerpoint"
            set originalSecurity to automation security
            try
                set automation security to msoAutomationSecurityForceDisable
                open inputFile
            on error messageText number errorNumber
                set automation security to originalSecurity
                error messageText number errorNumber
            end try
            set automation security to originalSecurity

            set staged to my findCopy(inputPath, hfsPath)
            if staged is missing value then error "PowerPoint did not open the temporary presentation"
            set sourceIndices to ""
            repeat with slideIndex from 1 to count slides of staged
                set transitionInfo to slide show transition of slide slideIndex of staged
                if not (hidden of transitionInfo) then
                    set sourceIndices to sourceIndices & slideIndex & linefeed
                else if includeHidden then
                    set hidden of transitionInfo to false
                    set sourceIndices to sourceIndices & slideIndex & linefeed
                end if
            end repeat
            -- PowerPoint for Mac's PDF export excludes hidden slides. PNG export via save is unreliable.
            if sourceIndices is not "" then save staged in outputFile as save as PDF
            close staged saving no
            return sourceIndices
        end tell
    end timeout
end run

on findCopy(inputPath, hfsPath)
    tell application id "com.microsoft.Powerpoint"
        repeat with candidate in presentations
            set candidatePath to full name of candidate
            considering case
                if candidatePath is inputPath or candidatePath is hfsPath then return contents of candidate
            end considering
        end repeat
    end tell
    return missing value
end findCopy
