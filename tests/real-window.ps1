# Makes this throwaway test machine the friend, for a helper somewhere else.
#
# Start opens the real Deskside window, reads the five words from it the way a
# screen reader would, and encrypts them for whoever started the test. Stay
# clicks Allow and Yes with the real mouse until the helper leaves.
param([ValidateSet('Start', 'Stay')][string]$Stage = 'Start', [int]$Minutes = 10)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force pictures | Out-Null

function Seal([string]$words) {
    [IO.File]::WriteAllBytes("$PWD\key.pem", [Convert]::FromBase64String($env:PUBLIC_KEY))
    [IO.File]::WriteAllText("$PWD\words.txt", $words)
    & 'C:\Program Files\Git\usr\bin\openssl.exe' pkeyutl -encrypt -pubin -inkey key.pem -pkeyopt rsa_padding_mode:oaep -in words.txt -out sealed.bin
    if ($LASTEXITCODE) { throw 'could not encrypt the words' }
}

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing
function Save-Screen($name) {
    $area = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $picture = [System.Drawing.Bitmap]::new($area.Width, $area.Height)
    [System.Drawing.Graphics]::FromImage($picture).CopyFromScreen(0, 0, 0, 0, $area.Size)
    $picture.Save("$PWD\pictures\$name.png")
}
$started = Get-Date
$app = if ($Stage -eq 'Start') { Start-Process dist\Deskside.exe -PassThru } else { Get-Process -Id (Get-Content friend.pid) }
$app.Id | Set-Content friend.pid
$root = [System.Windows.Automation.AutomationElement]::RootElement
$mine = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $app.Id)

function Get-Items {
    if ($app.HasExited) { throw "Deskside closed by itself with code $($app.ExitCode)" }
    $found = $root.FindFirst('Children', $mine)
    if ($found) { $found.FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_ } }
}
function Wait-For($what, [scriptblock]$check, $seconds = 60) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) {
        $found = & $check
        if ($found) { return $found }
        Start-Sleep -Milliseconds 300
    }
    Save-Screen 'missing'
    throw "never saw: $what"
}
function Find-Item($name) { Get-Items | Where-Object { $_.Current.Name -eq $name } | Select-Object -First 1 }
Add-Type -Namespace Test -Name Mouse -MemberDefinition '[DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint x, uint y, uint data, System.UIntPtr extra);'
function Press($name) {
    Click-On (Wait-For $name { Find-Item $name })
}
function Click-On($item) {
    $area = $item.Current.BoundingRectangle
    [System.Windows.Forms.Cursor]::Position = [System.Drawing.Point]::new($area.X + $area.Width / 2, $area.Y + $area.Height / 2)
    Start-Sleep -Milliseconds 150
    [Test.Mouse]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 60
    [Test.Mouse]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
}

if ($Stage -eq 'Start') {
    Wait-For 'the words' { Find-Item 'Copy the words' } | Out-Null
    if ($env:DESKSIDE_FILM) {
        # Beside the other windows, where the camera sees both.
        Add-Type -Namespace Test -Name Place -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetWindowPos(System.IntPtr window, System.IntPtr after, int x, int y, int wide, int tall, uint flags);'
        $area = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
        $window = [IntPtr]$root.FindFirst('Children', $mine).Current.NativeWindowHandle
        [Test.Place]::SetWindowPos($window, [IntPtr]::Zero, $area.Right - 470, 60, 0, 0, 1) | Out-Null
    }
    "The words were on screen after $([math]::Round(((Get-Date) - $started).TotalSeconds, 1)) seconds."
    # The picture is taken before the words are used up, but a new session
    # gets new words, so it gives nothing away once this run is over.
    $list = Get-Content crates\core\src\wordlist.txt
    $words = @(Get-Items | ForEach-Object { $_.Current.Name } | Where-Object { $list -ccontains $_ } | Select-Object -First 5)
    if ($words.Count -ne 5) { throw "expected five words, found $($words.Count)" }
    Seal ($words -join '-')
    return
}

Wait-For 'the Allow prompt' { Find-Item 'Allow' } ($Minutes * 60) | Out-Null
Start-Sleep 1
Save-Screen '2-allow'
Press 'Let Claude work'
Start-Sleep -Milliseconds 300
Press 'Allow'
Wait-For 'the connection' { Get-Items | Where-Object { $_.Current.Name -match 'is connected$' } } | Out-Null
Start-Sleep 1
Save-Screen '3-connected'
# A mouse that rests on the title bar must be left alone.
$bar = (Wait-For 'the window' { $root.FindFirst('Children', $mine) }).Current.BoundingRectangle
[System.Windows.Forms.Cursor]::Position = [System.Drawing.Point]::new($bar.X + 200, $bar.Y + 12)
Start-Sleep -Milliseconds 300
$parked = [System.Windows.Forms.Cursor]::Position
$moved = 1..40 | ForEach-Object { Start-Sleep -Milliseconds 75; [System.Windows.Forms.Cursor]::Position } | Where-Object { $_ -ne $parked }
"The resting mouse moved $(@($moved).Count) times in 3 seconds."
$end = (Get-Date).AddMinutes($Minutes)
$prompts = 0
while ((Get-Date) -lt $end) {
    if (Get-Items | Where-Object { $_.Current.Name -match 'has left$' }) { break }
    if (Find-Item 'Yes') {
        $prompts++
        Start-Sleep 1
        Save-Screen "4-prompt-$prompts"
        Press 'Yes'
    }
    $items = @(Get-Items)
    if ($items | Where-Object { $_.Current.Name -eq 'Skip this question' }) {
        # Claude asked something. Take its first answer.
        $others = 'Skip this question', 'Stop', 'Nothing to undo', 'Minimize', 'Maximize', 'Close'
        $answer = $items | Where-Object { $_.Current.ControlType.ProgrammaticName -eq 'ControlType.Button' -and $_.Current.Name -notin $others -and $_.Current.Name -notmatch '^Undo ' } | Select-Object -First 1
        Start-Sleep 1
        Save-Screen "4-question-$prompts"
        "Claude asked a question; the friend answers: $($answer.Current.Name)"
        Click-On $answer
        Start-Sleep 1
    }
    Start-Sleep -Milliseconds 400
}
Save-Screen '5-after'
Get-ChildItem "$env:LOCALAPPDATA\Deskside\sessions\*\log.txt" -ErrorAction SilentlyContinue | Select-Object -Last 1 | Copy-Item -Destination pictures
$app.CloseMainWindow() | Out-Null
if (-not $app.WaitForExit(8000)) { Stop-Process $app; throw 'the window did not close' }
"The friend answered $prompts prompts and closed the window."
if ($prompts -gt 12) { throw "it took $prompts clicks; some of them were lost" }

# What a person sees when they open the file they downloaded.
Set-Content dist\Deskside.exe -Stream Zone.Identifier -Value "[ZoneTransfer]`r`nZoneId=3`r`nHostUrl=https://github.com/"
Start-Process explorer.exe (Resolve-Path dist\Deskside.exe).Path
Start-Sleep 9
Save-Screen '6-downloaded'
Get-Process | Where-Object MainWindowTitle | Select-Object ProcessName, MainWindowTitle | Format-Table
