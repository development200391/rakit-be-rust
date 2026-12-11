[CmdletBinding()]
param(
    [string]$RepositoryRoot,
    [string]$MemoryRoot,
    [switch]$Check,
    [switch]$AsJson
)

# Routing happens in the index. An agent choosing which topics to read has the
# index and nothing else; a topic's own front matter becomes visible only after
# the file is open, by which point the decision is already made.
#
# So cue fields kept only in front matter are invisible exactly when they are
# needed. This copies them into the index line as a trailing comment, leaving
# the human-readable text untouched, and keeps them in sync afterwards.
#
# Measured on a 46-question set: moving the existing cue fields into the index
# raised recall@1 from 0.375 to 0.575 and MRR from 0.468 to 0.625 with no
# question lost. Nothing was written that the topics did not already declare.
#
# Extraction was tried and rejected. Generating anchors from a topic's own code
# spans, bold text, and headings produced 118 distinct stems that shared exactly
# one stem with 311 question stems, and changed no metric and no miss. Bodies
# are written in the vocabulary of answers - paths and symbols - while questions
# arrive in the vocabulary of symptoms. Do not retry extraction without solving
# that mismatch.

$ErrorActionPreference = 'Stop'
[System.Threading.Thread]::CurrentThread.CurrentCulture =
    [System.Globalization.CultureInfo]::InvariantCulture

$cueFields = @('keywords', 'scope', 'aliases', 'entities')
$anchorPattern = '\s*<!--\s*cues:.*?-->\s*$'

function Resolve-RepositoryRoot([string]$candidate) {
    if ($candidate) { return (Resolve-Path -LiteralPath $candidate).Path }
    $gitRoot = (& git rev-parse --show-toplevel 2>$null | Out-String).Trim()
    if ($LASTEXITCODE -ne 0 -or -not $gitRoot) {
        throw 'Run this script inside a Git repository or pass -RepositoryRoot.'
    }
    return (Resolve-Path -LiteralPath $gitRoot).Path
}

function Get-FrontMatterValue([string]$content, [string]$key) {
    $match = [regex]::Match(
        $content,
        '\A---\r?\n(?<frontmatter>.*?)\r?\n---(?:\r?\n|$)',
        [System.Text.RegularExpressions.RegexOptions]::Singleline
    )
    if (-not $match.Success) { return '' }
    foreach ($line in ($match.Groups['frontmatter'].Value -split '\r?\n')) {
        if ($line -match ('^\s*' + [regex]::Escape($key) + ':\s*(.*?)\s*$')) {
            $value = $Matches[1].Trim()
            if (
                $value.Length -ge 2 -and
                (($value.StartsWith("'") -and $value.EndsWith("'")) -or
                ($value.StartsWith('"') -and $value.EndsWith('"')))
            ) {
                $value = $value.Substring(1, $value.Length - 2)
            }
            return $value
        }
    }
    return ''
}

$resolvedRepositoryRoot = Resolve-RepositoryRoot $RepositoryRoot
if ($MemoryRoot) {
    if ([System.IO.Path]::IsPathRooted($MemoryRoot)) {
        $resolvedMemoryRoot = [System.IO.Path]::GetFullPath($MemoryRoot)
    }
    else {
        $resolvedMemoryRoot = [System.IO.Path]::GetFullPath((Join-Path $resolvedRepositoryRoot $MemoryRoot))
    }
}
else {
    $resolvedMemoryRoot = Join-Path (Join-Path $resolvedRepositoryRoot 'docs') 'agent-memory'
}

$indexPath = Join-Path $resolvedMemoryRoot 'MEMORY.md'
$topicRoot = Join-Path $resolvedMemoryRoot 'topics'
if (-not (Test-Path -LiteralPath $indexPath -PathType Leaf)) { throw "No index at $indexPath." }
if (-not (Test-Path -LiteralPath $topicRoot -PathType Container)) { throw "No topics under $resolvedMemoryRoot." }

$indexContent = Get-Content -LiteralPath $indexPath -Raw -Encoding UTF8
$indexNewline = "`n"
if ($indexContent.Contains("`r`n")) { $indexNewline = "`r`n" }
$indexLines = @($indexContent -split '\r?\n')

$updated = @()
$unchanged = @()
$withoutCues = @()
$unlinked = @()

foreach ($topicFile in (Get-ChildItem -LiteralPath $topicRoot -Filter '*.md' -File -Recurse | Sort-Object Name)) {
    $content = Get-Content -LiteralPath $topicFile.FullName -Raw -Encoding UTF8

    # Order follows the field order, and duplicates are dropped: scope often
    # repeats a keyword, and repeating it in the anchor only adds length.
    $seen = @{}
    $anchors = New-Object System.Collections.Generic.List[string]
    foreach ($field in $cueFields) {
        foreach ($piece in ((Get-FrontMatterValue $content $field) -split '[,;]')) {
            $term = $piece.Trim().Trim('"', "'")
            if (-not $term) { continue }
            $key = $term.ToLowerInvariant()
            if ($seen.ContainsKey($key)) { continue }
            $seen[$key] = $true
            $anchors.Add($term)
        }
    }
    if ($anchors.Count -eq 0) { $withoutCues += $topicFile.BaseName; continue }

    $lineIndex = -1
    for ($index = 0; $index -lt $indexLines.Count; $index += 1) {
        if ($indexLines[$index] -match [regex]::Escape("topics/$($topicFile.Name)")) { $lineIndex = $index; break }
    }
    if ($lineIndex -lt 0) { $unlinked += $topicFile.BaseName; continue }

    $desired = ($indexLines[$lineIndex] -replace $anchorPattern, '').TrimEnd() +
        ' <!-- cues: ' + (($anchors) -join ', ') + ' -->'
    if ($desired -eq $indexLines[$lineIndex]) { $unchanged += $topicFile.BaseName; continue }
    $indexLines[$lineIndex] = $desired
    $updated += $topicFile.BaseName
}

if ($updated.Count -gt 0 -and -not $Check) {
    [System.IO.File]::WriteAllText(
        $indexPath,
        ($indexLines -join $indexNewline),
        (New-Object System.Text.UTF8Encoding($false))
    )
}

if ($AsJson) {
    [ordered]@{
        indexPath = $indexPath.Substring($resolvedRepositoryRoot.Length).TrimStart('\', '/').Replace('\', '/')
        checkOnly = [bool]$Check
        updated = @($updated)
        unchanged = @($unchanged)
        topicsWithoutCueFields = @($withoutCues)
        topicsMissingFromIndex = @($unlinked)
    } | ConvertTo-Json -Depth 4
    if ($Check -and $updated.Count -gt 0) { exit 1 }
    return
}

Write-Host ''
if ($Check) { Write-Host 'Index anchor check (nothing written):' }
else { Write-Host 'Index anchors synchronized from topic cue fields:' }
Write-Host ''
Write-Host ('  in sync:      {0}' -f $unchanged.Count)
Write-Host ('  {0} {1}' -f $(if ($Check) { 'stale:       ' } else { 'updated:     ' }), $updated.Count)
foreach ($name in $updated) { Write-Host ("    " + $name) }
if ($withoutCues.Count -gt 0) {
    Write-Host ''
    Write-Host ('  no cue fields ({0}): {1}' -f $withoutCues.Count, (($withoutCues | Sort-Object) -join ', '))
    Write-Host '  Routing sees only their index line and description.'
}
if ($unlinked.Count -gt 0) {
    Write-Host ''
    Write-Host ('  not linked from the index ({0}): {1}' -f $unlinked.Count, (($unlinked | Sort-Object) -join ', '))
    Write-Host '  Unreachable by routing; link them or retire them.'
}

Write-Host ''
Write-Host 'Anchors repeat what the topics already declare. Adding a cue word is a'
Write-Host 'content decision: make it true of the topic, then re-run the routing'
Write-Host 'benchmark and check that no question regressed.'

if ($Check -and $updated.Count -gt 0) {
    Write-Host ''
    Write-Host 'Index anchors are stale. Run without -Check to update them.'
    exit 1
}
