[CmdletBinding()]
param(
    [string]$RepositoryRoot,
    [string]$MemoryRoot,
    [string[]]$TranscriptRoot,
    [int]$SinceDays = 30,
    [int]$MinHits = 3,
    [double]$MaxTermShare = 0.20,
    [int]$MinTermLength = 5,
    [int]$TopicListLimit = 20,
    [switch]$ShowTerms,
    [switch]$AsJson
)

# A new shared layer has no track record, and waiting a month for one wastes the
# evidence already on disk. Sessions that ran before the layer existed had to
# orient themselves from scratch every time. Where many separate sessions each
# re-entered the same domain, a topic that now covers that domain would have had
# something to offer.
#
# This is an estimate of opportunity, not a count of prevented incidents.
# Working in a domain is not the same as rediscovering it, so every number here
# is an upper bound and every row is a candidate for review. Nothing produced by
# this script may be written into the incident ledger: the ledger records what
# actually happened while an agent was present, and backfilling it from
# inference is the exact failure this layer exists to prevent.
#
# Like the usage report, this reads session transcripts only, never a native
# memory store, and emits counts, topic names, and terms taken from the shared
# memory's own front matter. No transcript content is emitted.

$ErrorActionPreference = 'Stop'
[System.Threading.Thread]::CurrentThread.CurrentCulture =
    [System.Globalization.CultureInfo]::InvariantCulture

$invocationPattern = [regex]::new(
    '"type"\s*:\s*"(?:tool_use|function_call|local_shell_call|custom_tool_call)"',
    [System.Text.RegularExpressions.RegexOptions]::Compiled
)
$writeToolPattern = [regex]::new(
    '"(?:Write|Edit|MultiEdit|NotebookEdit|apply_patch)"|apply_patch',
    [System.Text.RegularExpressions.RegexOptions]::Compiled
)

function Resolve-RepositoryRoot([string]$candidate) {
    if ($candidate) {
        return (Resolve-Path -LiteralPath $candidate).Path
    }
    $gitRoot = (& git rev-parse --show-toplevel 2>$null | Out-String).Trim()
    if ($LASTEXITCODE -ne 0 -or -not $gitRoot) {
        throw 'Run this script inside a Git repository or pass -RepositoryRoot.'
    }
    return (Resolve-Path -LiteralPath $gitRoot).Path
}

function Get-FrontMatter([string]$content) {
    $match = [regex]::Match(
        $content,
        '\A---\r?\n(?<frontmatter>.*?)\r?\n---(?:\r?\n|$)',
        [System.Text.RegularExpressions.RegexOptions]::Singleline
    )
    $metadata = @{}
    if (-not $match.Success) { return $metadata }
    foreach ($line in ($match.Groups['frontmatter'].Value -split '\r?\n')) {
        if ($line -match '^\s*([A-Za-z][A-Za-z0-9_-]*):\s*(.*?)\s*$') {
            $value = $Matches[2].Trim()
            if (
                $value.Length -ge 2 -and
                (($value.StartsWith("'") -and $value.EndsWith("'")) -or
                ($value.StartsWith('"') -and $value.EndsWith('"')))
            ) {
                $value = $value.Substring(1, $value.Length - 2)
            }
            $metadata[$Matches[1]] = $value
        }
    }
    return $metadata
}

function Find-TranscriptSources([string]$repositoryRoot) {
    $userHome = $env:USERPROFILE
    if (-not $userHome) { $userHome = $env:HOME }
    if (-not $userHome) { return @() }

    $sources = @()

    $claudeProjects = Join-Path (Join-Path $userHome '.claude') 'projects'
    if (Test-Path -LiteralPath $claudeProjects -PathType Container) {
        $slug = $repositoryRoot.Replace(':', '-').Replace('\', '-').Replace('/', '-')
        $projectDirectory = Join-Path $claudeProjects $slug
        if (Test-Path -LiteralPath $projectDirectory -PathType Container) {
            $sources += [pscustomobject]@{
                Client = 'claude-code'
                Path = $projectDirectory
                ScopedToRepository = $true
            }
        }
    }

    $codexSessions = Join-Path (Join-Path $userHome '.codex') 'sessions'
    if (Test-Path -LiteralPath $codexSessions -PathType Container) {
        $sources += [pscustomobject]@{
            Client = 'codex'
            Path = $codexSessions
            ScopedToRepository = $false
        }
    }

    return $sources
}

function Get-Median([double[]]$values) {
    if ($values.Count -eq 0) { return 0 }
    $sorted = @($values | Sort-Object)
    return $sorted[[int][Math]::Floor($sorted.Count / 2)]
}

$resolvedRepositoryRoot = Resolve-RepositoryRoot $RepositoryRoot

$transcriptRepositoryRoot = $resolvedRepositoryRoot
$worktreeLines = @(& git -C $resolvedRepositoryRoot worktree list --porcelain 2>$null)
foreach ($line in $worktreeLines) {
    if ($line -match '^worktree\s+(.+)$') {
        $transcriptRepositoryRoot = ($Matches[1] -replace '/', '\').TrimEnd('\')
        break
    }
}

if ($MemoryRoot) {
    if ([System.IO.Path]::IsPathRooted($MemoryRoot)) {
        $resolvedMemoryRoot = [System.IO.Path]::GetFullPath($MemoryRoot)
    }
    else {
        $resolvedMemoryRoot = [System.IO.Path]::GetFullPath(
            (Join-Path $resolvedRepositoryRoot $MemoryRoot)
        )
    }
}
else {
    $resolvedMemoryRoot = Join-Path (Join-Path $resolvedRepositoryRoot 'docs') 'agent-memory'
}
$memoryRelative = $resolvedMemoryRoot.Substring($resolvedRepositoryRoot.Length).TrimStart('\', '/').Replace('\', '/')

$topicRoot = Join-Path $resolvedMemoryRoot 'topics'
if (-not (Test-Path -LiteralPath $topicRoot -PathType Container)) {
    throw "No topics directory under $memoryRelative. Bootstrap the layer first."
}

# Terms come from the shared memory's own front matter, so the estimate asks a
# precise question: which sessions worked where a topic now claims coverage?
$termOwners = @{}
$topicNames = @()
foreach ($topicFile in (Get-ChildItem -LiteralPath $topicRoot -Filter '*.md' -File -Recurse | Sort-Object Name)) {
    $metadata = Get-FrontMatter (Get-Content -LiteralPath $topicFile.FullName -Raw -Encoding UTF8)
    if ($metadata['status'] -eq 'superseded') { continue }
    $topicName = $topicFile.BaseName
    $topicNames += $topicName

    $raw = New-Object System.Collections.Generic.List[string]

    # Scope entries are repository paths and evidence locators name real files.
    # Both are already precise, so they skip the prose test below.
    if ($metadata.ContainsKey('scope')) {
        foreach ($piece in ($metadata['scope'] -split ';')) { $raw.Add($piece) }
    }
    if ($metadata.ContainsKey('verified_against')) {
        $filePattern = '[A-Za-z0-9_.-]+\.(?:py|ts|tsx|js|jsx|ya?ml|json|ps1|sh|sql|conf|toml)\b'
        foreach ($fileMatch in [regex]::Matches($metadata['verified_against'], $filePattern)) {
            $raw.Add($fileMatch.Value)
        }
    }

    # Keywords are written to route a human question, not to fingerprint a
    # transcript. A plain word such as "agent" or "tools" occurs in every
    # session and would make every topic look busy. Keep only terms unlikely to
    # occur in ordinary prose: paths, symbols, compounds, and phrases.
    if ($metadata.ContainsKey('keywords')) {
        foreach ($piece in ($metadata['keywords'] -split '[,;]')) {
            $candidate = $piece.Trim().Trim('"', "'")
            $isPhrase = $candidate.Contains(' ')
            $hasSymbolShape = $candidate -match '[_./\\-]'
            $hasInnerCapital = $candidate -cmatch '.[A-Z]'
            $isLongAsciiWord = ($candidate -cmatch '^[A-Za-z0-9]{8,}$')
            if ($isPhrase -or $hasSymbolShape -or $hasInnerCapital -or $isLongAsciiWord) {
                $raw.Add($candidate)
            }
        }
    }

    foreach ($piece in $raw) {
        $term = $piece.Trim().Trim('"', "'").ToLowerInvariant()
        if ($term.Length -lt $MinTermLength) { continue }
        if ($term -match '^\d+$') { continue }

        $variants = @($term)
        if ($term.Contains('/')) {
            $variants += $term.Replace('/', '\')
            $variants += $term.Replace('/', '\\')
        }
        foreach ($variant in $variants) {
            if (-not $termOwners.ContainsKey($variant)) { $termOwners[$variant] = @{} }
            $termOwners[$variant][$topicName] = $true
        }
    }
}

# A term claimed by two topics cannot tell them apart, so it is not evidence
# about either one.
$ambiguousTerms = @()
foreach ($term in @($termOwners.Keys)) {
    if ($termOwners[$term].Count -gt 1) {
        $ambiguousTerms += $term
        $termOwners.Remove($term)
    }
}
if ($termOwners.Count -eq 0) {
    throw 'No distinctive terms could be derived. Add keywords or scope to the topics.'
}

$orderedTerms = @($termOwners.Keys | Sort-Object -Property Length -Descending)
$termPattern = [regex]::new(
    ($orderedTerms | ForEach-Object { [regex]::Escape($_) }) -join '|',
    (
        [System.Text.RegularExpressions.RegexOptions]::Compiled -bor
        [System.Text.RegularExpressions.RegexOptions]::IgnoreCase
    )
)

$sources = @()
if ($TranscriptRoot) {
    foreach ($candidate in $TranscriptRoot) {
        if (Test-Path -LiteralPath $candidate -PathType Container) {
            $sources += [pscustomobject]@{
                Client = 'override'
                Path = (Resolve-Path -LiteralPath $candidate).Path
                ScopedToRepository = $true
            }
        }
        else {
            Write-Warning "Transcript root not found: $candidate"
        }
    }
}
else {
    $sources = @(Find-TranscriptSources $transcriptRepositoryRoot)
}

$cutoff = [DateTime]::UtcNow.AddDays(-$SinceDays)
$sessions = @()
$sourceSummaries = @()

foreach ($source in $sources) {
    $files = @(
        Get-ChildItem -LiteralPath $source.Path -Filter '*.jsonl' -File -Recurse -ErrorAction SilentlyContinue |
            Where-Object { $_.LastWriteTimeUtc -ge $cutoff }
    )
    $considered = 0

    foreach ($file in $files) {
        if ($file.FullName -match '[\\/]subagents[\\/]') { continue }

        if (-not $source.ScopedToRepository) {
            $repositoryMarkers = @(
                $transcriptRepositoryRoot,
                $transcriptRepositoryRoot.Replace('\', '\\'),
                $transcriptRepositoryRoot.Replace('\', '/')
            )
            $mentions = @(
                Select-String -LiteralPath $file.FullName -SimpleMatch -Pattern $repositoryMarkers -List -ErrorAction SilentlyContinue
            )
            if ($mentions.Count -eq 0) { continue }
        }
        $considered += 1

        # Hits are counted only before the session's first write. Editing a file
        # mentions its domain constantly; that is work, not orientation.
        $hits = @{}
        $invocations = 0

        foreach ($line in [System.IO.File]::ReadLines($file.FullName)) {
            if (-not $invocationPattern.IsMatch($line)) { continue }
            # Nothing after the first write counts, so stop reading the file.
            if ($writeToolPattern.IsMatch($line)) { break }
            $invocations += 1

            $seenOnLine = @{}
            foreach ($termMatch in $termPattern.Matches($line)) {
                $term = $termMatch.Value.ToLowerInvariant()
                if ($seenOnLine.ContainsKey($term)) { continue }
                $seenOnLine[$term] = $true
                if ($hits.ContainsKey($term)) { $hits[$term] = $hits[$term] + 1 }
                else { $hits[$term] = 1 }
            }
        }

        $sessions += [pscustomobject]@{
            Client = $source.Client
            File = $file.Name
            OrientationInvocations = $invocations
            Hits = $hits
            Date = $file.LastWriteTimeUtc.ToString('yyyy-MM-dd')
        }
    }

    $sourceSummaries += [pscustomobject]@{
        Client = $source.Client
        Path = $source.Path
        FilesInWindow = $files.Count
        Relevant = $considered
    }
}

# A term that shows up in most sessions describes the repository, not a topic.
# Dropping it here rather than by hand keeps the filter honest and reproducible.
$termSessions = @{}
foreach ($session in $sessions) {
    foreach ($term in $session.Hits.Keys) {
        if ($termSessions.ContainsKey($term)) { $termSessions[$term] = $termSessions[$term] + 1 }
        else { $termSessions[$term] = 1 }
    }
}
$commonTerms = @()
$keptTerms = @{}
foreach ($term in $termOwners.Keys) {
    $seen = 0
    if ($termSessions.ContainsKey($term)) { $seen = $termSessions[$term] }
    if ($sessions.Count -gt 0 -and ($seen / [double]$sessions.Count) -gt $MaxTermShare) {
        $commonTerms += $term
        continue
    }
    $keptTerms[$term] = $true
}

$topicSessions = @{}
foreach ($topicName in $topicNames) { $topicSessions[$topicName] = New-Object System.Collections.Generic.List[int] }

foreach ($session in $sessions) {
    $perTopic = @{}
    foreach ($entry in $session.Hits.GetEnumerator()) {
        if (-not $keptTerms.ContainsKey($entry.Key)) { continue }
        $owner = @($termOwners[$entry.Key].Keys)[0]
        if ($perTopic.ContainsKey($owner)) { $perTopic[$owner] = $perTopic[$owner] + $entry.Value }
        else { $perTopic[$owner] = $entry.Value }
    }
    foreach ($entry in $perTopic.GetEnumerator()) {
        if ($entry.Value -lt $MinHits) { continue }
        $topicSessions[$entry.Key].Add($entry.Value)
    }
}

# A topic about process or agreements owns no paths and no symbols, so this
# method cannot see it at all. Reporting that as "zero sessions" would read as
# "never needed", which is a different and unearned claim.
$measurableTopics = @{}
foreach ($term in $keptTerms.Keys) { $measurableTopics[@($termOwners[$term].Keys)[0]] = $true }
$unmeasurableTopics = @($topicNames | Where-Object { -not $measurableTopics.ContainsKey($_) })

$rows = @()
foreach ($topicName in $topicNames) {
    if (-not $measurableTopics.ContainsKey($topicName)) { continue }
    $counts = @($topicSessions[$topicName])
    $rows += [pscustomobject]@{
        Topic = $topicName
        Sessions = $counts.Count
        # The first session in a domain must discover it; only the ones after
        # that could have been served by memory.
        Repeats = [Math]::Max($counts.Count - 1, 0)
        MedianHits = [int](Get-Median ([double[]]$counts))
    }
}
$rows = @($rows | Sort-Object -Property Repeats, Sessions -Descending)
$totalRepeats = [int](($rows | Measure-Object -Property Repeats -Sum).Sum)
$coveredTopics = @($rows | Where-Object { $_.Sessions -gt 0 }).Count

if ($AsJson) {
    [ordered]@{
        memoryRoot = $memoryRelative
        windowDays = $SinceDays
        minHits = $MinHits
        maxTermShare = $MaxTermShare
        sources = @($sourceSummaries | ForEach-Object {
            [ordered]@{ client = $_.Client; path = $_.Path; filesInWindow = $_.FilesInWindow; relevant = $_.Relevant }
        })
        sessionsAnalyzed = $sessions.Count
        termsKept = $keptTerms.Count
        termsDroppedAsCommon = $commonTerms.Count
        termsDroppedAsAmbiguous = $ambiguousTerms.Count
        topicsWithSessions = $coveredTopics
        topicsWithoutFingerprint = @($unmeasurableTopics)
        repeatedOrientation = $totalRepeats
        topics = @($rows | ForEach-Object {
            [ordered]@{ topic = $_.Topic; sessions = $_.Sessions; repeats = $_.Repeats; medianHits = $_.MedianHits }
        })
    } | ConvertTo-Json -Depth 6
    return
}

Write-Host ''
Write-Host ("Rediscovery estimate: {0} (last {1} day(s))" -f $memoryRelative, $SinceDays)
Write-Host ''
if ($sourceSummaries.Count -eq 0) {
    Write-Host 'No transcript source found. Pass -TranscriptRoot to point at session logs.'
    return
}
foreach ($summary in $sourceSummaries) {
    Write-Host ('  {0,-12} {1} file(s) in window, {2} about this repository' -f `
        $summary.Client, $summary.FilesInWindow, $summary.Relevant)
}
Write-Host ''
Write-Host ('Sessions analyzed:  {0} (top-level only)' -f $sessions.Count)
Write-Host ('Terms:              {0} kept, {1} dropped as too common, {2} as ambiguous' -f `
    $keptTerms.Count, $commonTerms.Count, $ambiguousTerms.Count)
Write-Host ('Threshold:          {0}+ orienting tool call(s) in one domain' -f $MinHits)

Write-Host ''
Write-Host ('  {0,-42} {1,8} {2,8} {3,12}' -f 'topic', 'sessions', 'repeats', 'median hits')
$shown = 0
foreach ($row in $rows) {
    if ($shown -ge $TopicListLimit) { break }
    Write-Host ('  {0,-42} {1,8} {2,8} {3,12}' -f $row.Topic, $row.Sessions, $row.Repeats, $row.MedianHits)
    $shown += 1
}

Write-Host ''
Write-Host ('Repeated orientation: {0} session(s) beyond the first, across {1} of {2} measurable topic(s).' -f `
    $totalRepeats, $coveredTopics, $rows.Count)
if ($unmeasurableTopics.Count -gt 0) {
    Write-Host ''
    Write-Host ('Not measurable this way ({0}): no path or symbol to fingerprint.' -f $unmeasurableTopics.Count)
    Write-Host ('  ' + (($unmeasurableTopics | Sort-Object) -join ', '))
    Write-Host '  These are unjudged here, not unused.'
}
if ($commonTerms.Count -gt 0) {
    Write-Host ''
    Write-Host ('Dropped as too common (>{0:P0} of sessions):' -f $MaxTermShare)
    Write-Host ('  ' + (($commonTerms | Sort-Object) -join ', '))
}

if ($ShowTerms) {
    # Every number above rests on these terms. A row is only as trustworthy as
    # the fingerprint behind it, so make it inspectable rather than implied.
    $termsByTopic = @{}
    foreach ($term in $keptTerms.Keys) {
        $owner = @($termOwners[$term].Keys)[0]
        if (-not $termsByTopic.ContainsKey($owner)) {
            $termsByTopic[$owner] = New-Object System.Collections.Generic.List[string]
        }
        $termsByTopic[$owner].Add($term)
    }
    Write-Host ''
    Write-Host 'Terms behind each topic:'
    foreach ($topicName in $topicNames) {
        if (-not $termsByTopic.ContainsKey($topicName)) {
            Write-Host ('  {0}: none survived filtering' -f $topicName)
            continue
        }
        Write-Host ('  {0}: {1}' -f $topicName, ((@($termsByTopic[$topicName]) | Sort-Object) -join ', '))
    }
}

Write-Host ''
Write-Host 'This is an upper bound on opportunity, not a count of prevented work:'
Write-Host 'working in a domain is not the same as rediscovering it. Review the rows'
Write-Host 'with the most repeats first, and never copy these numbers into the'
Write-Host 'incident ledger - that ledger records only what an agent witnessed.'
Write-Host ''
Write-Host 'Counts only: no transcript content is read into this report.'
