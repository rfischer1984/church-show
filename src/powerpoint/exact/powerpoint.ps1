$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)

$inputFile = $env:CHURCH_SHOW_EXACT_INPUT
$imageDir = $env:CHURCH_SHOW_EXACT_OUTPUT
$includeHidden = $env:CHURCH_SHOW_EXACT_HIDDEN -eq '1'

if ($env:CHURCH_SHOW_EXACT_MODE -eq 'cleanup') {
    # Best effort after a stalled helper. Attach only to an already-running app.
    try {
        $app = [Runtime.InteropServices.Marshal]::GetActiveObject('PowerPoint.Application')
        foreach ($candidate in $app.Presentations) {
            if ([string]::Equals($candidate.FullName, $inputFile, [StringComparison]::OrdinalIgnoreCase)) {
                $candidate.Close()
                break
            }
        }
    } catch {}
    exit
}

$presentation = $null
try {
    $app = New-Object -ComObject PowerPoint.Application
    $security = $app.AutomationSecurity
    try {
        $app.AutomationSecurity = 3 # msoAutomationSecurityForceDisable
        # ReadOnly, Untitled, WithWindow (MsoTriState).
        $presentation = $app.Presentations.Open($inputFile, -1, 0, 0)
    } finally {
        $app.AutomationSecurity = $security
    }

    if (![string]::Equals($presentation.FullName, $inputFile, [StringComparison]::OrdinalIgnoreCase)) {
        $presentation = $null
        throw 'PowerPoint did not open the temporary presentation.'
    }

    $slides = $presentation.Slides
    $setup = $presentation.PageSetup
    $scale = 1920.0 / [Math]::Max($setup.SlideWidth, $setup.SlideHeight)
    $width = [Math]::Max(1, [int]($setup.SlideWidth * $scale))
    $height = [Math]::Max(1, [int]($setup.SlideHeight * $scale))
    for ($index = 1; $index -le $slides.Count; $index++) {
        $slide = $slides.Item($index)
        if ($includeHidden -or ($slide.SlideShowTransition.Hidden -eq 0)) {
            $name = 'slide-' + $index.ToString('D6', [Globalization.CultureInfo]::InvariantCulture) + '.png'
            $slide.Export([IO.Path]::Combine($imageDir, $name), 'PNG', $width, $height)
            [Console]::WriteLine($index.ToString([Globalization.CultureInfo]::InvariantCulture))
        }
    }
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
} finally {
    if ($null -ne $presentation -and
        [string]::Equals($presentation.FullName, $inputFile, [StringComparison]::OrdinalIgnoreCase)) {
        $presentation.Close()
    }
}
