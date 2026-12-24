on run argv
    set inputFile to POSIX file (item 1 of argv) as alias
    set outputFile to POSIX file (item 2 of argv)
    set includeHidden to item 3 of argv is "include"
    if item 4 of argv is "cleanup" then
        if application id "com.apple.iWork.Keynote" is running then
            with timeout of 5 seconds
                set staged to my findCopy(inputFile)
                if staged is not missing value then
                    tell application id "com.apple.iWork.Keynote" to close staged saving no
                end if
            end timeout
        end if
        return ""
    end if

    with timeout of 100 seconds
        tell application id "com.apple.iWork.Keynote"
            -- The result is the document opened from our copy. An imported PowerPoint
            -- may be an unsaved Keynote document whose file property is missing.
            set opened to open inputFile
            if class of opened is list then set opened to item 1 of opened
            set stagedId to id of opened
            set staged to document id stagedId
            try
                set sourceIndices to ""
                repeat with slideIndex from 1 to count slides of staged
                    if includeHidden or not (skipped of slide slideIndex of staged) then
                        set sourceIndices to sourceIndices & slideIndex & linefeed
                    end if
                end repeat
                if sourceIndices is not "" then
                    export staged to outputFile as slide images with properties {image format:PNG, skipped slides:includeHidden, all stages:false, export style:IndividualSlides}
                end if
            on error messageText number errorNumber
                try
                    close staged saving no
                end try
                error messageText number errorNumber
            end try
            close staged saving no
            return sourceIndices
        end tell
    end timeout
end run

on findCopy(inputFile)
    tell application id "com.apple.iWork.Keynote"
        repeat with candidate in documents
            set candidateFile to file of candidate
            if candidateFile is not missing value then
                if (candidateFile as alias) is inputFile then return contents of candidate
            end if
        end repeat
    end tell
    return missing value
end findCopy
