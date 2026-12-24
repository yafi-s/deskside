# Reads PowerShell commands with PowerShell's own parser and reports what they
# contain, so that effect.rs can decide about them. It never runs any of them.
#
# inspect.rs starts one hidden PowerShell with a small loader, writes this file
# to it up to the line "#end", and then the requests: base64 of a command as
# UTF-8, one on each line. The answer is one line of ASCII JSON, {"ok":false} if
# the command could not be read for any reason. On a locked-down PC (constrained
# language) the parser is out of reach and the loader answers for this file.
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
# Only a keyword where a statement can begin counts, not the word in a text or
# the key in @{ Configuration = 1 }. A name in brackets may follow directly.
$loads = '(?i)(?<=(?:^|[;{}()\]&|=>\n\r])\s*)(?:using(?>\s+|`|<#[\s\S]*?#>|#[^\r\n]*)+(?:module|assembly)|(?:configuration|workflow)(?![\w.:*/\\-]|\s*=))'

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

function Get-PlainName([string]$name) { $name -replace '^(global|script|local|private):', '' }

# Looks through brackets: ('a') is 'a', and @('a','b') is 'a','b'.
function Get-Inner($ast) {
    while ($true) {
        $kind = $ast.GetType().Name
        if ($kind -eq 'CommandExpressionAst' -and -not $ast.Redirections.Count) { $ast = $ast.Expression; continue }
        elseif ($kind -eq 'PipelineAst') { $line = $ast }
        elseif ($kind -eq 'ParenExpressionAst') { $line = $ast.Pipeline }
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
            if ($inner.Splatted -and $tables[(Get-PlainName $name)]) { return New-Value $tables[(Get-PlainName $name)].text $false $inner }
            if (-not $inner.Splatted -and $name -in 'true', 'false', 'null') {
                return New-Value ('$' + $name.ToLowerInvariant()) $true $inner
            }
        }
    }
    New-Value $ast.Extent.Text $false $inner
}

# What an element of a command passes on. After --% the rest of the line is one
# element, which programs receive as separate words.
function Get-Given($element) {
    $all = $element.Parent.CommandElements
    if ($element.StringConstantType -eq 'BareWord') {
        if ($element.Value -eq '--%') { return }
        if ($all.Count -gt 2 -and $all[-1] -eq $element -and $all[-2].Extent.Text -eq '--%') {
            foreach ($word in [regex]::Matches($element.Value, '(?:[^\s"]|"[^"]*"?)+')) {
                New-Value $word.Value.Replace('"', '') ($name -eq 'cmd' -or $word.Value -notmatch '%[^%]+%') $element
            }
            return
        }
    }
    Get-Values $element
}

# The options in a table that is written out in this command and given as @name.
# A value counts as constant only if nothing else can have changed the table.
function Get-Splatted($command) {
    foreach ($element in $command.CommandElements) {
        if (-not $element.Splatted) { continue }
        $name = Get-PlainName $element.VariablePath.UserPath
        $table = $tables[$name]
        $sure = $table.whole -eq 1 -and $table.uses -eq $uses[$name] -and $whole -notmatch '(?i)variable|\b([sn]v|set)\s'
        $keys = @(foreach ($pair in $table.pairs) { $pair[0] })
        foreach ($pair in $table.pairs) {
            $items = @(Get-Values $pair[1])
            $known = $sure -and $items.Count -eq 1 -and $items[0].constant -and @($keys -eq $pair[0]).Count -eq 1
            if (-not $known) { foreach ($item in $items) { $item.constant = $false } }
            $value = if ($known) { $items[0].text }
            if (Test-Off $pair[0] $value) { continue }
            @{ name = $pair[0]; value = $value; constant = $known; items = $items }
        }
    }
}

# "-WhatIf:$false" is no trial run, and must not look like one.
function Test-Off([string]$option, $value) { $option -match '^(wi|wh(a(t(if?)?)?)?)$' -and $value -ne '$true' }

function Resolve-Name([string]$written) {
    # Windows ignores dots and spaces at the end of a file name.
    $name = $written.ToLowerInvariant().Trim('"') -replace '(?<=[^. \\/])[. ]+$', '' -replace '^\$\{?env:comspec\}?$', 'cmd'
    $leaf = $name -replace '^.*[\\/]', ''
    if ($leaf -match '~\d+\.(exe|com|cmd|bat)$') { throw 'a shortened name could be any program' }
    $base = $leaf -replace '\.(exe|com|cmd|bat)$', ''
    if (-not $base) { return $name }
    $folder = $name.Substring(0, $name.Length - $leaf.Length)
    if ($base -eq $leaf -and $folder -match '^(|microsoft\.\w+(\.\w+)*\\|cimcmdlets\\|appx\\|storage\\|nettcpip\\|smbshare\\)$') {
        if ($aliases.ContainsKey($base)) { return $aliases[$base] }
        return $base -replace '-(app|msix)(package|volume)', '-appx$2'
    }
    # A program file that is called like a cmdlet must not pass for that cmdlet.
    if ($base -match '^(get|set|new|add|clear|push|pop|start|receive|select|sort|where|foreach|format|measure|group|compare|test|out|write|convert\w*|join|split|resolve|show|find|wait|import|export|update|debug|tee)-') {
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
        foreach ($value in Get-Given $element) {
            if ($value.ast.GetType().Name -eq 'ScriptBlockExpressionAst') { New-Value $value.text.Substring(1, $value.text.Length - 2).Trim() $true $value.ast }
            else { $value }
        }
    }
}

# The text of all these words. If part of it is not known, none of it counts.
function Join-Known($words) {
    foreach ($word in $words) { if (-not $word.constant) { throw 'unknown text for a shell' } }
    @(foreach ($word in $words) { $word.text }) -join ' '
}

# Throws if this command itself gives the environment variable another text.
function Confirm-Unchanged([string]$variable) {
    $variable = [regex]::Escape($variable)
    if ($whole -match "(?i)env:$variable\}?\s*\+?=|\b(set|new|add)(-item|-content|env\w+|\s)[^;&\r\n]{0,40}?\b$variable") { throw 'a variable with a new text' }
}

# The shell that a text with variables names: "$env:WINDIR\System32\cmd.exe" is
# cmd, wherever that folder is.
function Resolve-Shell([string]$written) {
    $shell = Resolve-Name $written
    if ($shell -notin $shells) { return }
    foreach ($known in [regex]::Matches($written, '(?i)env:([\w()]+)')) { Confirm-Unchanged $known.Groups[1].Value }
    $shell
}

# cmd reads a line differently. This rewrites it so that PowerShell's parser
# sees the same commands. What it still cannot read is reported as unread.
function ConvertFrom-CmdLine([string]$line) {
    # cmd takes the first and the last quote away, except around a program.
    if ($line -notmatch '(?i)^"[a-z]:\\[^"&<>()@^|]+\.(exe|com|bat|cmd)"[^"&<>()@^|]*$') { $line = $line -replace '(?s)^"(.*)"', '$1' }
    # A quote that does not count, and text put together by cmd itself.
    if ($line -match '\^"|%[\w()]+:[^%]*%') { throw 'unknown text for cmd' }
    foreach ($known in [regex]::Matches($line, '%([\w()]+)%')) { Confirm-Unchanged $known.Groups[1].Value }
    # Ordinary characters in cmd that would hide text from PowerShell.
    $line = $line -replace "--%|['#``$\u2018-\u201F]|(?<=\S\s*)@(?=[({`"])", '_' -replace '\^', ''
    $line = $line -replace '&&|\|\||(?<![<>])&', ';' -replace '%([\w()]+)%', '$${env:$1}'
    # Where a command begins: "@call rd/s/q x" is "rd /s /q x", and a quoted
    # name is a program and not a text.
    $begin = '(?i)(^\s*|[;|(\r\n]\s*)'
    $line = $line -replace ($begin + '(?:[@,=]\s*|call(?=[\s@,=])\s*)+'), '$1'
    $line = $line -replace ($begin + '(cd|chdir|copy|del|dir|echo|erase|md|mkdir|move|rd|ren|rename|rmdir|set|start|type)(?=[\\.:,=+"])[,=]?'), '$1$2 '
    $line = $line -replace ($begin + '([^\s;|("/]+)(?=/)'), '$1$2 ' -replace '(?i)(?<=\s(?:/[a-z])+)(?=/)', ' '
    # Nor does cmd know -WhatIf.
    $line = $line -replace '(?i)(?<=\s)[-\u2013-\u2015](?=w(i|h\w*)(\W|$))', '_'
    # Programs in cmd, but aliases in PowerShell.
    $line -replace ($begin + '(sc|curl|wget|where|sort|fc|write|mount)(?=\s|$)'), '$1$2.exe' -replace ($begin + '(?=["$])'), '$1& '
}

# The command line inside a call of another shell. A shell by itself counts as
# harmless in effect.rs, so text that it runs but that is not known here throws.
function Get-ShellText([string]$shell, $words) {
    for ($i = 0; $i -lt $words.Count; $i++) {
        $word = $words[$i].text.Trim()
        if ($shell -eq 'cmd') {
            if (-not $words[$i].constant) { throw 'unknown text for cmd' }
            if ($word -notmatch '^(?s)((?:\s*/[adefqstuv][^/\s]*)*)\s*/[ckr](.*)$') {
                if ($word -notmatch '^(\s*/[?adefqstuv][^/\s]*)+$') { throw 'an unknown option for cmd' }
                continue
            }
            $words[$i] = New-Value $Matches[2] $true
            for ($n = $i + 1; $n -lt $words.Count; $n++) {
                if ($words[$n].text -match '(?i)^[a-z]:\\[^"]* [^"]*\.(exe|com|bat|cmd)$') { $words[$n].text = '"' + $words[$n].text + '"' }
            }
            $line = (Join-Known $words[$i..$words.Count]).Trim()
            if ($line.Contains('!') -and $command.Extent.Text -match '/v') { throw 'variables that cmd fills in later' }
            return ConvertFrom-CmdLine $line
        }
        $isFile = $shell -eq 'pwsh'   # What it takes a word without an option for.
        if ($word -match '^(?:[-\u2013-\u2015]{1,2}|/)([\w?]+)$') {
            $option = $Matches[1]
            if ($option -match '^(nol|noe|nop|noni|sta$|mta$|h$|help$|\?)' -or ($isFile -and $option -match '^(i|interactive|l|login)$')) { continue }
            if ($option -match '^(ex\w*|ep|w|win\w*|wo\w*|wd|v|ver\w*|i|in\w*|if|o|out\w*|of|psc\w*|conf\w*|cus\w*)$') {
                # The next word is its value. An option that this version does
                # not have would make both of them the beginning of a command.
                if (++$i -lt $words.Count -and (-not $words[$i].constant -or $words[$i].text -match '[;|&(){}\r\n]')) { throw 'an odd value' }
                continue
            }
            $isFile = 'file' -like "$option*"
            if (-not $isFile -and 'command' -notlike "$option*") { throw 'encoded text or an unknown option' }
            if (++$i -ge $words.Count) { return }
        }
        elseif ($word -match '^[-\u2013-\u2015/]+\w+:') { throw 'an unknown option' }
        if (-not $isFile) {
            $text = Join-Known $words[$i..$words.Count]
            if ($text -eq '-') { throw 'reads its commands from the input' }
            return $text
        }
        if ($words[$i].text -eq '-') { throw 'reads its commands from the input' }
        if ($words[$i].constant) { return "& '" + $words[$i].text.Replace("'", "''") + "'" }
        return '& ' + $words[$i].text
    }
}

# Command text handed to another shell or to Invoke-Expression.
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
        # Unknown code needs no error here: effect.rs never trusts this command.
        if (@(foreach ($part in $code) { $part.constant }) -contains $false) { return }
        return Join-Known $code
    }
    # Start-Process cmd '/c ...' is a call of that shell too.
    $words = @(foreach ($p in Get-Splatted $command) { if ('filepath' -like "$($p.name)*") { $p.items } }) + @($words)
    for ($i = 0; $i -lt $words.Count; $i++) {
        $shell = if ($words[$i].ast) { Resolve-Shell $words[$i].text }
        if (-not $shell) { continue }
        $given = @(foreach ($p in $params) { if ($p.name -like 'a*') { $p.items } })
        if (-not $given) { for ($i++; $i -lt $words.Count -and $words[$i].ast; $i++) { $given += $words[$i] } }
        if ($given) { "$shell " + (Join-Known $given) }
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
    elseif ($written.GetType().Name -ne 'ScriptBlockExpressionAst') { $name = Resolve-Shell $raw }
    $values = @()
    $params = @(for ($i = 1; $i -lt $elements.Count; $i++) {
        $given = $elements[$i]
        if ($given.GetType().Name -ne 'CommandParameterAst') { $values += @(Get-Given $given); continue }
        $param = $given.ParameterName.ToLowerInvariant()
        $given = $given.Argument
        if ($given) {
            $values += @(Get-Values $given)
            if (Test-Off $param $given.Extent.Text) { continue }
        }
        elseif ($i + 1 -lt $elements.Count -and $elements[$i + 1].GetType().Name -ne 'CommandParameterAst') { $given = $elements[$i + 1] }
        $items = @(if ($given) { Get-Values $given })
        # A list has no single value; its parts are in "items".
        $known = $items.Count -eq 1 -and $items[0].constant
        @{ name = $param; value = $(if ($known) { $items[0].text }); constant = $known; items = $items }
    }) + @(Get-Splatted $command)
    foreach ($p in $params) {
        # "-OutVariable function:x" fills more than ordinary variables.
        if ($p.name -match '^([oewip]v|sv|(out|error|warning|information|session)v\w*|pi\w*|var\w*)$') { foreach ($item in $p.items) { Read-Variable $item.text.TrimStart('+') } }
    }
    # effect.rs knows shells by their names only.
    if ($name -in 'set-alias', 'new-alias' -or ($name -in 'set-item', 'new-item', 'set-content' -and $command.Extent.Text -match 'alias:')) {
        foreach ($item in $values + @(foreach ($p in $params) { $p.items })) { if ((Resolve-Name $item.text) -in $shells) { throw 'a new name for a shell' } }
    }
    $op = @{ Ampersand = '&'; Dot = '.' }[[string]$command.InvocationOperator]
    if ($name -in $shells -or $name -in 'invoke-expression', 'start-process') {
        $words = @(Get-Words $command)
        # One that stays open after its text also runs what comes from a pipe.
        $stays = @(foreach ($word in $words) { $word.text }) -match $(if ($name -eq 'cmd') { '^\s*(/\w[^/\s]*\s*)*/k' } else { '^\s*[-\u2013-\u2015/]+noe' })
        $texts = @(foreach ($text in Get-Nested $name $command $params $words) { if ($text) { $text } })
        foreach ($text in $texts) { $found.nested.Add($text) }
        # A shell in a pipe without a text of its own runs what it is fed.
        if ((-not $texts -or $stays) -and $name -in $shells -and $command.Parent.PipelineElements[0] -ne $command) { throw 'fed from a pipe' }
    }
    $found.commands.Add(@{ name = $name; raw = $raw; op = [string]$op; params = $params; args = $values })
}

function Read-Call($call) {
    $on = $call.Expression
    $target = if ($on.GetType().Name -eq 'TypeExpressionAst') { $on.TypeName.FullName }
    $member = if ($call.Member.GetType().Name -eq 'StringConstantExpressionAst') { $call.Member.Value.ToLowerInvariant() }
    $given = @(foreach ($argument in $call.Arguments) { Get-Values $argument })
    $runs = $member -in 'newscriptblock', 'invokescript', 'addscript' -or ($member -eq 'create' -and $target -match '(^|\.)scriptblock$')
    if ($runs -and $given -and $given[0].constant) { $found.nested.Add($given[0].text) }
    if ($member -eq 'addcommand' -and $given -and $given[0].constant) { $found.nested.Add("& '" + $given[0].text.Replace("'", "''") + "'") }
    $found.calls.Add(@{ target = "$target"; static = $call.Static; member = $member; args = $given })
    # $files.ForEach('Delete', $true) calls that method on each of them.
    if ($member -eq 'foreach' -and $given -and $given[0].ast.GetType().Name -notin 'ScriptBlockExpressionAst', 'TypeExpressionAst') {
        $named = if ($given[0].constant) { $given[0].text.ToLowerInvariant() }
        $found.calls.Add(@{ target = ''; static = $false; member = $named; args = @($given | & { process { if ($_ -ne $given[0]) { $_ } } }) })
    }
}

# class A : B { A() : base('x') { } } makes a B.
function Read-Base($call) {
    $given = @(foreach ($argument in $call.Arguments) { Get-Values $argument })
    for ($class = $call; $class -and $class.GetType().Name -ne 'TypeDefinitionAst'; $class = $class.Parent) { }
    if ($given -and $class.BaseTypes.Count) {
        $found.calls.Add(@{ target = $class.BaseTypes[0].TypeName.FullName; static = $true; member = 'new'; args = $given })
    }
}

# Notes a variable that gets a value, unless it is an ordinary one: with a drive
# in its name it can be a file, a function or an alias, and the default
# parameters silently change what later commands do.
function Read-Variable([string]$variable) {
    if (-not [System.Management.Automation.VariablePath]::new($variable).IsVariable -or $variable -like '*PSDefaultParameterValues') { $found.sets.Add('$' + $variable) }
}

# Notes an assignment, unless it only fills an ordinary variable.
function Read-Target($left) {
    while ($true) {
        $left = Get-Inner $left
        $kind = $left.GetType().Name
        if ($kind -notin 'ConvertExpressionAst', 'AttributedExpressionAst') { break }
        $left = $left.Child
    }
    if ($kind -eq 'ArrayLiteralAst') { foreach ($part in $left.Elements) { Read-Target $part } }
    elseif ($kind -eq 'VariableExpressionAst') { Read-Variable $left.VariablePath.UserPath }
    else { $found.sets.Add($left.Extent.Text) }
}

# A long text is reported in pieces that overlap, so that no word is lost.
# effect.rs trusts no list that reaches 200.
function Add-String([string]$text) {
    for ($from = 0; $from -lt $text.Length; $from += 440) {
        # Half of a surrogate pair would not be valid JSON.
        if ([char]::IsLowSurrogate($text[$from]) -and $from) { $from-- }
        $length = [math]::Min(500, $text.Length - $from)
        if ([char]::IsHighSurrogate($text[$from + $length - 1])) { $length-- }
        $part = $text.Substring($from, $length)
        if ($found.strings.Count -ge 200) { return }
        if ($seen.Add($part)) { $found.strings.Add($part) }
        if ($from + $length -ge $text.Length) { break }
    }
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
    if ($text -match $loads -or $text.Contains([char]0)) { throw 'loads code, or takes forever' }
    $whole = $text
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $tokens = $errors = $null
    $tree = [System.Management.Automation.Language.Parser]::ParseInput($text, [ref]$tokens, [ref]$errors)
    if ($errors.Count) { throw 'cannot be read' }
    $script:size = 0
    $tables = @{}
    $uses = @{}   # How often a variable is mentioned, other than as @name.
    $seen = [System.Collections.Generic.HashSet[string]]::new()
    $found = @{ ok = $true }
    foreach ($key in 'commands', 'calls', 'sets', 'writes', 'env', 'functions', 'types', 'strings', 'nested') {
        $found[$key] = [System.Collections.Generic.List[object]]::new()
    }
    $nodes = $tree.FindAll({ $true }, $true)
    $depth = [System.Collections.Generic.Dictionary[object, int]]::new()
    foreach ($node in $nodes) {
        # Lists in lists by the hundred would take forever, or end PowerShell.
        $level = if ($node.Parent) { $depth[$node.Parent] + 1 } else { 0 }
        if ($level -gt 400) { throw 'too deep' }
        $depth[$node] = $level
        if ($node.GetType().Name -eq 'AssignmentStatementAst') { Read-Table $node.Left $node.Right }
        elseif ($node.GetType().Name -eq 'VariableExpressionAst' -and -not $node.Splatted) { $uses[(Get-PlainName $node.VariablePath.UserPath)]++ }
        elseif ($node.GetType().Name -eq 'InvokeMemberExpressionAst' -and $node.Member.Value -eq 'Add' -and $node.Arguments.Count -eq 2) {
            Read-Table $node $node.Arguments[1]
        }
    }
    foreach ($node in $nodes) {
        if ($clock.ElapsedMilliseconds -gt 3000) { throw 'takes too long' }
        switch ($node.GetType().Name) {
            'CommandAst' { Read-Command $node }
            'InvokeMemberExpressionAst' { Read-Call $node }
            # FindAll leaves this kind of call out, but not what it stands in.
            'CommandExpressionAst' { if ($node.Expression.GetType().Name -eq 'BaseCtorInvokeMemberExpressionAst') { Read-Base $node.Expression } }
            'AssignmentStatementAst' { Read-Target $node.Left }
            'ForEachStatementAst' { Read-Target $node.Variable }
            'ParameterAst' { Read-Target $node.Name }
            'DataStatementAst' { if ($node.Variable) { Read-Variable $node.Variable } }
            'UnaryExpressionAst' { if ($node.TokenKind -match 'PlusPlus|MinusMinus') { Read-Target $node.Child } }
            'FileRedirectionAst' {
                $to = @(Get-Values $node.Location)[0].text
                if ($to -notin '$null', 'nul') { $found.writes.Add($to) }
            }
            'VariableExpressionAst' {
                if ($node.VariablePath.UserPath -like '*PSDefaultParameterValues') { Read-Variable $node.VariablePath.UserPath }
                if ($node.VariablePath.DriveName -eq 'env') { $found.env.Add($node.VariablePath.UserPath.Substring(4).ToLowerInvariant()) }
            }
            # The methods of a class are no commands.
            'FunctionDefinitionAst' { if ($node.Parent.GetType().Name -ne 'FunctionMemberAst') { $found.functions.Add((Get-PlainName $node.Name.ToLowerInvariant())) } }
            { $_ -in 'TypeExpressionAst', 'TypeConstraintAst' } { $found.types.Add($node.TypeName.FullName.ToLowerInvariant()) }
            'StringConstantExpressionAst' { Add-String $node.Value }
            'ExpandableStringExpressionAst' { Read-Expandable $node }
        }
    }
    foreach ($key in 'sets', 'env', 'types', 'nested') { $found[$key] = @([System.Linq.Enumerable]::Distinct($found[$key])) }
    ConvertTo-Text $found
}

# Remembers $a = @{ b = 1 }, $a.b = 1, $a['b'] = 1 and $a.Add('b', 1), for a later @a.
function Read-Table($left, $right) {
    $table = Get-Inner $right
    while ($left.GetType().Name -eq 'ConvertExpressionAst') { $left = $left.Child }
    while ($table.GetType().Name -eq 'ConvertExpressionAst') { $table = $table.Child }
    $key = switch ($left.GetType().Name) {
        'InvokeMemberExpressionAst' { $left.Arguments[0]; $left = $left.Expression }
        'MemberExpressionAst' { $left.Member; $left = $left.Expression }
        'IndexExpressionAst' { $left.Index; $left = $left.Target }
    }
    if (-not $left.VariablePath -or (-not $key -and $table.GetType().Name -ne 'HashtableAst')) { return }
    $name = Get-PlainName $left.VariablePath.UserPath
    $known = $tables[$name]
    if (-not $known) { $known = $tables[$name] = @{ text = ''; whole = 0; uses = 0; pairs = [System.Collections.Generic.List[object]]::new() } }
    $known.uses++
    if ($key) {
        $option = @(Get-Values $key)[0]
        if (-not $option.constant) { $known.whole = 99 }   # It could be any of the options.
        $known.pairs.Add(@($option.text.ToLowerInvariant(), $right))
        return
    }
    $known.whole++
    $known.text += $right.Extent.Text
    foreach ($pair in $table.KeyValuePairs) {
        $option = @(Get-Values $pair.Item1)[0]
        if (-not $option.constant) { $known.whole = 99 }
        $known.pairs.Add(@($option.text.ToLowerInvariant(), $pair.Item2))
    }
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
