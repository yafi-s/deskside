# Reads PowerShell commands with PowerShell's own parser and reports what they
# contain, so that risk.rs can decide about them. It never runs any of them.
#
# Deskside starts "powershell.exe -NoProfile -NonInteractive -Command <loader>"
# once and writes this file to it, followed by the requests. The loader is
#
#   $full = $ExecutionContext.SessionState.LanguageMode -eq 'FullLanguage';
#   $input | ForEach-Object {
#     if ($ready) { if ($full) { Write-Answer $_ } else { '{"ok":false}' } }
#     elseif ($_ -cne '#end') { $text += $_ + [char]10 }
#     else { $ready = $true; if ($full) { . ([scriptblock]::Create($text)) } } }
#
# A request is one line: base64 of the command as UTF-8. The answer is one line
# of ASCII JSON, {"ok":false} if the command could not be read for any reason.
# On a locked-down PC (constrained language) the parser is out of reach, so the
# loader answers that to everything.
#
# Neither this text nor a command may go on the command line instead: Windows'
# virus protection judges command lines and stops some for the words in them.
#
# Only the language and .NET are used here, no cmdlets, so no module is loaded.

$ErrorActionPreference = 'Stop'
$PSModuleAutoLoadingPreference = 'None'
# Otherwise "I" and "i" are different letters on a Turkish PC.
[System.Threading.Thread]::CurrentThread.CurrentCulture = [cultureinfo]::InvariantCulture

$shells = 'powershell', 'pwsh', 'cmd'

# What a command name means in Windows PowerShell 5.1, whatever this PC has set.
$aliases = @{}
foreach ($pair in (-split @'
%=foreach-object ?=where-object ac=add-content asnp=add-pssnapin cat=get-content cd=set-location cfs=convertfrom-string chdir=set-location clc=clear-content
clear=clear-host clhy=clear-history cli=clear-item clp=clear-itemproperty cls=clear-host clv=clear-variable cnsn=connect-pssession compare=compare-object
copy=copy-item cp=copy-item cpi=copy-item cpp=copy-itemproperty curl=invoke-webrequest cvpa=convert-path dbp=disable-psbreakpoint del=remove-item diff=compare-object
dir=get-childitem dnsn=disconnect-pssession ebp=enable-psbreakpoint echo=write-output epal=export-alias epcsv=export-csv epsn=export-pssession erase=remove-item
etsn=enter-pssession exsn=exit-pssession fc=format-custom fhx=format-hex fl=format-list foreach=foreach-object ft=format-table fw=format-wide gal=get-alias
gbp=get-psbreakpoint gc=get-content gci=get-childitem gcm=get-command gcs=get-pscallstack gdr=get-psdrive ghy=get-history gi=get-item gjb=get-job gl=get-location
gm=get-member gmo=get-module gp=get-itemproperty gps=get-process gpv=get-itempropertyvalue group=group-object gsn=get-pssession gsnp=get-pssnapin gsv=get-service
gu=get-unique gv=get-variable gwmi=get-wmiobject h=get-history history=get-history icm=invoke-command iex=invoke-expression ihy=invoke-history ii=invoke-item
ipal=import-alias ipcsv=import-csv ipmo=import-module ipsn=import-pssession irm=invoke-restmethod ise=powershell_ise iwmi=invoke-wmimethod iwr=invoke-webrequest
kill=stop-process lp=out-printer ls=get-childitem man=help md=mkdir measure=measure-object mi=move-item mount=new-psdrive move=move-item mp=move-itemproperty
mv=move-item nal=new-alias ndr=new-psdrive ni=new-item nmo=new-module npssc=new-pssessionconfigurationfile nsn=new-pssession nv=new-variable ogv=out-gridview
oh=out-host popd=pop-location ps=get-process pushd=push-location pwd=get-location r=invoke-history rbp=remove-psbreakpoint rcjb=receive-job rcsn=receive-pssession
rd=remove-item rdr=remove-psdrive ren=rename-item ri=remove-item rjb=remove-job rm=remove-item rmdir=remove-item rmo=remove-module rni=rename-item
rnp=rename-itemproperty rp=remove-itemproperty rsn=remove-pssession rsnp=remove-pssnapin rujb=resume-job rv=remove-variable rvpa=resolve-path rwmi=remove-wmiobject
sajb=start-job sal=set-alias saps=start-process sasv=start-service sbp=set-psbreakpoint sc=set-content select=select-object set=set-variable shcm=show-command
si=set-item sl=set-location sleep=start-sleep sls=select-string sort=sort-object sp=set-itemproperty spjb=stop-job spps=stop-process spsv=stop-service
start=start-process sujb=suspend-job sv=set-variable swmi=set-wmiinstance tee=tee-object trcm=trace-command type=get-content wget=invoke-webrequest
where=where-object wjb=wait-job write=write-output gcb=get-clipboard scb=set-clipboard gin=get-computerinfo gtz=get-timezone stz=set-timezone
gip=get-netipconfiguration tnc=test-netconnection gcim=get-ciminstance icim=invoke-cimmethod ncim=new-ciminstance rcim=remove-ciminstance scim=set-ciminstance
gcai=get-cimassociatedinstance gcls=get-cimclass gcms=get-cimsession ncms=new-cimsession rcms=remove-cimsession ncso=new-cimsessionoption
rcie=register-cimindicationevent glu=get-localuser nlu=new-localuser rlu=remove-localuser slu=set-localuser elu=enable-localuser dlu=disable-localuser
rnlu=rename-localuser glg=get-localgroup nlg=new-localgroup rlg=remove-localgroup slg=set-localgroup rnlg=rename-localgroup glgm=get-localgroupmember
algm=add-localgroupmember rlgm=remove-localgroupmember gsmbs=get-smbshare nsmbs=new-smbshare rsmbs=remove-smbshare ssmbs=set-smbshare grsmba=grant-smbshareaccess
rksmba=revoke-smbshareaccess blsmba=block-smbshareaccess ulsmba=unblock-smbshareaccess gsmba=get-smbshareaccess gsmbm=get-smbmapping nsmbm=new-smbmapping
rsmbm=remove-smbmapping gsmbsc=get-smbserverconfiguration ssmbsc=set-smbserverconfiguration gsmbcc=get-smbclientconfiguration ssmbcc=set-smbclientconfiguration
initialize-volume=format-volume flush-volume=write-volumecache inmo=install-module upmo=update-module fimo=find-module pumo=publish-module
'@)) {
    $at = $pair.IndexOf('=')
    $aliases[$pair.Substring(0, $at)] = $pair.Substring($at + 1)
}

# Merely parsing these loads modules or assemblies, so they are never parsed.
# Only a keyword where a statement can begin counts, not the word in a text.
$loads = '(?i)(?<=(?:^|[;{}()\]&|=>\n\r])\s*)(?:using(?>\s+|`|<#[\s\S]*?#>|#[^\n]*)+(?:module|assembly)|(?:configuration|workflow)[\s`<#])'

function ConvertTo-Text($value) {
    if ($null -eq $value) { return 'null' }
    if ($value -is [bool]) { return $(if ($value) { 'true' } else { 'false' }) }
    if ($value -is [hashtable]) {
        $parts = foreach ($key in $value.Keys) { if ($key -ne 'ast') { '"' + $key + '":' + (ConvertTo-Text $value[$key]) } }
        return '{' + ($parts -join ',') + '}'
    }
    if ($value -isnot [string]) { return '[' + (@(foreach ($part in $value) { ConvertTo-Text $part }) -join ',') + ']' }
    # Nested blocks repeat their text at every level. This keeps that bounded.
    $script:size += $value.Length
    if ($script:size -gt 1000000 -or $clock.ElapsedMilliseconds -gt 3000) { throw 'too much to report' }
    $value = $value.Replace('\', '\\').Replace('"', '\"')
    if ($value -cmatch '[^ -~]') {
        foreach ($c in [System.Collections.Generic.HashSet[char]]::new($value.ToCharArray())) {
            $code = [int]$c
            if ($code -lt 32 -or $code -gt 126) { $value = $value.Replace([string]$c, '\u' + $code.ToString('x4')) }
        }
    }
    '"' + $value + '"'
}

function New-Value([string]$text, [bool]$constant, $ast) { @{ text = $text; constant = $constant; ast = $ast } }

# Looks through brackets: ('a') is 'a', and @('a','b') is 'a','b'.
function Get-Inner($ast) {
    while ($true) {
        $kind = $ast.GetType().Name
        if ($kind -eq 'ParenExpressionAst') { $line = $ast.Pipeline }
        elseif ($kind -eq 'ArrayExpressionAst' -and $ast.SubExpression.Statements.Count -eq 1) {
            $line = $ast.SubExpression.Statements[0]
        }
        else { return $ast }
        if ($line.GetType().Name -ne 'PipelineAst' -or $line.PipelineElements.Count -ne 1) { return $ast }
        $only = $line.PipelineElements[0]
        if ($only.GetType().Name -ne 'CommandExpressionAst' -or $only.Redirections.Count) { return $ast }
        $ast = $only.Expression
    }
}

# The values an argument stands for: several for a list, otherwise one.
function Get-Values($ast) {
    $inner = Get-Inner $ast
    switch ($inner.GetType().Name) {
        'ArrayLiteralAst' {
            foreach ($element in $inner.Elements) { Get-Values $element }
            return
        }
        'StringConstantExpressionAst' { return New-Value $inner.Value $true $inner }
        'ConstantExpressionAst' {
            return New-Value ([Convert]::ToString($inner.Value, [cultureinfo]::InvariantCulture)) $true $inner
        }
        'UnaryExpressionAst' {
            if ($inner.TokenKind -eq 'Minus' -and $inner.Child.GetType().Name -eq 'ConstantExpressionAst') {
                return New-Value $inner.Extent.Text $true $inner
            }
        }
        'VariableExpressionAst' {
            $name = $inner.VariablePath.UserPath
            # Show what @name holds, when it is written out in this command.
            if ($inner.Splatted -and $tables[$name]) { return New-Value $tables[$name] $false $inner }
            if (-not $inner.Splatted -and $name -in 'true', 'false', 'null') {
                return New-Value ('$' + $name.ToLowerInvariant()) $true $inner
            }
        }
    }
    New-Value $ast.Extent.Text $false $inner
}

function Resolve-Name([string]$written) {
    $name = $written.ToLowerInvariant()
    $leaf = $name -replace '^.*[\\/]', ''
    $base = $leaf -replace '\.(exe|com|cmd|bat)$', ''
    if (-not $base) { return $name }
    $folder = $name.Substring(0, $name.Length - $leaf.Length)
    if ($base -eq $leaf -and $folder -match '^(|microsoft\.\w+(\.\w+)*\\|cimcmdlets\\|appx\\|storage\\|nettcpip\\|smbshare\\)$') {
        if ($aliases.ContainsKey($base)) { return $aliases[$base] }
        return $base -replace '-(app|msix)(package|volume)', '-appx$2'
    }
    # A program file that is called like a cmdlet must not pass for that cmdlet.
    if ($base -match '^(get|select|sort|where|foreach|format|measure|group|compare|test|out|write|convert\w*|join|split|resolve|show|find|wait|import|export)-') {
        return $name
    }
    $base
}

# The words a program receives, with its options written out again. Only words
# that are not options have an "ast".
function Get-Words($command) {
    foreach ($element in $command.CommandElements) {
        if ($element -eq $command.CommandElements[0]) { continue }
        if ($element.GetType().Name -eq 'CommandParameterAst') {
            New-Value $element.Extent.Text (-not $element.Argument -or (Get-Values $element.Argument).constant -eq $true)
            continue
        }
        foreach ($value in Get-Values $element) {
            if ($value.ast.GetType().Name -eq 'ScriptBlockExpressionAst') { New-Value $value.text.Substring(1, $value.text.Length - 2).Trim() $true $value.ast }
            elseif ($value.text -ne '--%') { $value }
        }
    }
}

# The text of all these words, or nothing if part of it is not known.
function Join-Known($words) {
    foreach ($word in $words) { if (-not $word.constant) { return } }
    if ($words) { @(foreach ($word in $words) { $word.text }) -join ' ' }
}

# cmd reads a line differently. This rewrites it so that PowerShell's parser
# sees the same commands. What it still cannot read is reported as unread.
function ConvertFrom-CmdLine([string]$line) {
    # Ordinary characters in cmd that would hide text from PowerShell.
    $line = $line -replace "--%|['#``\u2018-\u201F]", '_' -replace '\^', ''
    $line = $line -replace '&&|\|\||(?<![<>])&', ';' -replace '%([^%\s]+)%', '$${env:$1}'
    # Programs in cmd, but aliases in PowerShell.
    $line -replace '(?i)(^|[;|(])([\s@]*)(sc|curl|wget|where|sort|fc|write|mount)(?=\s|$)', '$1$2$3.exe' -replace '(^|[;|(])\s*@', '$1'
}

# The command line inside a call of another shell.
function Get-ShellText([string]$shell, $words) {
    for ($i = 0; $i -lt $words.Count; $i++) {
        $word = $words[$i].text
        if ($shell -eq 'cmd') {
            if ($word -notmatch '^(?s)(\s*/[adefqstuv][^/\s]*)*\s*/[ckr](.*)$') { continue }
            $words[$i] = New-Value $Matches[2] $words[$i].constant
            $text = Join-Known $words[$i..$words.Count]
            if ($text) { ConvertFrom-CmdLine ($text.Trim() -replace '^"(.*)"$', '$1') }
            return
        }
        if ($word -match '^(?:[-\u2013-\u2015]{1,2}|/)(\w+)$') {
            $option = $Matches[1]
            if ('file' -like "$option*" -or $option -match '^(e|ec|en.*)$') { return }
            if ('command' -notlike "$option*") {
                if ($option -notmatch '^(no|sta$|mta$|i$|interactive|l$|login)') { $i++ }   # The next word is its value.
                continue
            }
            $i++
        }
        elseif ($shell -eq 'pwsh') { return }   # It takes this for a script file.
        $text = if ($i -lt $words.Count) { Join-Known $words[$i..$words.Count] }
        if ($text -ne '-') { $text }   # "-" means: read commands from the input.
        return
    }
}

# Command text handed to another shell or to Invoke-Expression, if it is known.
function Get-Nested([string]$name, $command, $params, $words) {
    if ($name -in $shells) { return Get-ShellText $name $words }
    if ($name -eq 'invoke-expression') {
        $code = @(foreach ($p in $params) { if ('command' -like "$($p.name)*") { $p.items } })
        if (-not $code) {
            # The value of another option must not be mistaken for the code:
            # "$x | iex -ErrorAction Stop" has none that is known.
            $taken = @(foreach ($p in $params) { foreach ($item in $p.items) { $item.ast } })
            $code = @(foreach ($word in $words) { if ($word.ast -and -not $taken.Contains($word.ast)) { $word } })
        }
        $line = $command.Parent.PipelineElements
        if (-not $code -and $line.Count -gt 1 -and $line[1] -eq $command -and $line[0].GetType().Name -eq 'CommandExpressionAst') {
            $code = @(Get-Values $line[0].Expression)
        }
        return Join-Known $code
    }
    # Start-Process cmd '/c ...' is a call of that shell too.
    for ($i = 0; $i -lt $words.Count; $i++) {
        $shell = if ($words[$i].ast) { Resolve-Name $words[$i].text }
        if ($shell -notin $shells) { continue }
        $given = @(foreach ($p in $params) { if ($p.name -like 'a*') { $p.items } })
        if (-not $given) { for ($i++; $i -lt $words.Count -and $words[$i].ast; $i++) { $given += $words[$i] } }
        $text = Join-Known $given
        if ($text) { "$shell $text" }
        return
    }
}

function Read-Command($command) {
    $elements = $command.CommandElements
    $written = Get-Inner $elements[0]
    $raw = $elements[0].Extent.Text
    $name = $null
    if ($written.GetType().Name -eq 'StringConstantExpressionAst') {
        $raw = $written.Value
        $name = Resolve-Name $raw
    }
    $values = @()
    $params = @(for ($i = 1; $i -lt $elements.Count; $i++) {
        $given = $elements[$i]
        if ($given.GetType().Name -ne 'CommandParameterAst') { $values += @(Get-Values $given); continue }
        $param = $given.ParameterName.ToLowerInvariant()
        $given = $given.Argument
        if ($given) { $values += @(Get-Values $given) }
        elseif ($i + 1 -lt $elements.Count -and $elements[$i + 1].GetType().Name -ne 'CommandParameterAst') { $given = $elements[$i + 1] }
        $items = @(if ($given) { Get-Values $given })
        # A list has no single value; its parts are in "items".
        $known = $items.Count -eq 1 -and $items[0].constant
        @{ name = $param; value = $(if ($known) { $items[0].text }); constant = $known; items = $items }
    })
    $op = @{ Ampersand = '&'; Dot = '.' }[[string]$command.InvocationOperator]
    $runs = $name -in $shells -or $name -eq 'invoke-expression' -or
        ($name -eq 'start-process' -and @(foreach ($v in $values) { if ((Resolve-Name $v.text) -in $shells) { $v } }))
    $texts = @(if ($runs) { Get-Nested $name $command $params @(Get-Words $command) })
    foreach ($text in $texts) { $found.nested.Add($text) }
    # "unread": this runs further commands, but which ones is not known here.
    $found.commands.Add(@{ name = $name; raw = $raw; op = [string]$op; params = $params; args = $values
            unread = [bool]$runs -and -not $texts })
}

function Read-Call($call) {
    $on = $call.Expression
    $target = if ($on.GetType().Name -eq 'TypeExpressionAst') { $on.TypeName.FullName }
    $member = if ($call.Member.GetType().Name -eq 'StringConstantExpressionAst') { $call.Member.Value.ToLowerInvariant() }
    $given = @(foreach ($argument in $call.Arguments) { Get-Values $argument })
    $runs = $member -in 'newscriptblock', 'invokescript', 'addscript' -or ($member -eq 'create' -and $target -match '(^|\.)scriptblock$')
    $known = $runs -and $given -and $given[0].constant
    if ($known) { $found.nested.Add($given[0].text) }
    $found.calls.Add(@{ target = "$target"; static = $call.Static; member = $member; args = $given; unread = $runs -and -not $known })
}

# Notes an assignment, unless it only fills an ordinary variable.
function Read-Target($left) {
    $left = Get-Inner $left
    $kind = $left.GetType().Name
    if ($kind -eq 'ArrayLiteralAst') { foreach ($part in $left.Elements) { Read-Target $part } }
    elseif ($kind -in 'ConvertExpressionAst', 'AttributedExpressionAst') { Read-Target $left.Child }
    # Setting the default parameters silently changes what later commands do.
    elseif ($kind -ne 'VariableExpressionAst' -or -not $left.VariablePath.IsVariable -or
        $left.VariablePath.UserPath -like '*PSDefaultParameterValues') { $found.sets.Add($left.Extent.Text) }
}

function Add-String([string]$text) {
    if ($text.Length -gt 500) {
        # Half of a surrogate pair would not be valid JSON.
        $text = $text.Substring(0, $(if ([char]::IsHighSurrogate($text[499])) { 499 } else { 500 }))
    }
    if ($text -and $found.strings.Count -lt 200 -and -not $found.strings.Contains($text)) { $found.strings.Add($text) }
}

# Of "a $b c" only the parts around the variables are known.
function Read-Expandable($node) {
    $source = $node.Extent.Text
    $from = 0
    $parts = @(foreach ($inner in $node.NestedExpressions) {
        $to = $inner.Extent.StartOffset - $node.Extent.StartOffset
        if ($to -gt $from) { $source.Substring($from, $to - $from) }
        $from = $inner.Extent.EndOffset - $node.Extent.StartOffset
    }) + $source.Substring($from)
    foreach ($part in $parts) {
        Add-String (($part -replace '`[nrt0]', ' ' -replace '`(.)', '$1') -replace '^@?["\u201C-\u201E]\r?\n?|\r?\n?["\u201C-\u201E]@?$', '')
    }
}

function Read-All([string]$text) {
    if ($text -match $loads) { throw 'loads code' }
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $tokens = $errors = $null
    $tree = [System.Management.Automation.Language.Parser]::ParseInput($text, [ref]$tokens, [ref]$errors)
    if ($errors.Count) { throw 'cannot be read' }
    $script:size = 0
    $tables = @{}
    $found = @{ ok = $true }
    foreach ($key in 'commands', 'calls', 'sets', 'writes', 'env', 'functions', 'types', 'strings', 'nested') {
        $found[$key] = [System.Collections.Generic.List[object]]::new()
    }
    $nodes = $tree.FindAll({ $true }, $true)
    foreach ($node in $nodes) {
        if ($node.GetType().Name -eq 'AssignmentStatementAst' -and $node.Right.Expression -is [System.Management.Automation.Language.HashtableAst] -and
            $node.Left.VariablePath) { $tables[$node.Left.VariablePath.UserPath] += $node.Right.Extent.Text }
    }
    foreach ($node in $nodes) {
        if ($clock.ElapsedMilliseconds -gt 3000) { throw 'takes too long' }
        switch ($node.GetType().Name) {
            'CommandAst' { Read-Command $node }
            'InvokeMemberExpressionAst' { Read-Call $node }
            'AssignmentStatementAst' { Read-Target $node.Left }
            'UnaryExpressionAst' { if ($node.TokenKind -match 'PlusPlus|MinusMinus') { Read-Target $node.Child } }
            'FileRedirectionAst' {
                $to = @(Get-Values $node.Location)[0].text
                if ($to -notin '$null', 'nul') { $found.writes.Add($to) }
            }
            'VariableExpressionAst' {
                if ($node.VariablePath.DriveName -eq 'env') { $found.env.Add($node.VariablePath.UserPath.Substring(4).ToLowerInvariant()) }
            }
            'FunctionDefinitionAst' { $found.functions.Add(($node.Name.ToLowerInvariant() -replace '^(global|script|local|private):', '')) }
            { $_ -in 'TypeExpressionAst', 'TypeConstraintAst' } { $found.types.Add($node.TypeName.FullName.ToLowerInvariant()) }
            'StringConstantExpressionAst' { Add-String $node.Value }
            'ExpandableStringExpressionAst' { Read-Expandable $node }
        }
    }
    foreach ($key in 'env', 'types', 'nested') { $found[$key] = @([System.Linq.Enumerable]::Distinct($found[$key])) }
    ConvertTo-Text $found
}

function Write-Answer([string]$line) {
    try {
        # Strict: text that is not UTF-8 throws instead of being guessed at.
        $answer = Read-All ([System.Text.UTF8Encoding]::new($false, $true).GetString([Convert]::FromBase64String($line)))
    }
    catch { $answer = '{"ok":false}' }
    [Console]::Out.Write($answer + "`n")
    [Console]::Out.Flush()
}

# The first use of each part is slow, so that happens before the first request.
$null = Read-All 'gci "$env:X\a" -r | ? { [math]::Round($_.L / 1MB) -gt 1 } | select a, @{n="b";e={"$($_.c) d"}} > $null; $a.b = 1; cmd /c "a"'
#end
