[CmdletBinding()]
param(
    [string]$RepositoryRoot,
    [string]$MemoryRoot,
    [string[]]$TranscriptRoot,
    [int]$SinceDays = 30,
    [int]$TopicListLimit = 12,
    [switch]$AsJson
)

# Answers the first question about a shared-memory layer: is it actually used?
# Session transcripts are a record of behaviour, not another client's beliefs,
# so counting them is allowed where reading another client's memory store is
# not. This script never opens a native-memory directory, and it never emits
# transcript content - only counts, file names, and timestamps.

$ErrorActionPreference = 'Stop'
[System.Threading.Thread]::CurrentThread.CurrentCulture =
    [System.Globalization.CultureInfo]::InvariantCulture

# Count tool invocations only. Tool results repeat the same paths and would
# otherwise double every read.
$invocationPattern = '"type"\s*:\s*"(?:tool_use|function_call|local_shell_call|custom_tool_call)"'
$writeToolPattern = '"(?:Write|Edit|MultiEdit|NotebookEdit|apply_patch)"|apply_patch|>\s*[^>]*agent-memory'
$readToolPattern = '"(?:Read|Grep|Glob|Select-String)"|\bcat\b|Get-Content|rg\s|grep\s'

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

# Known transcript locations. Session logs only - never a memory store such as
# .codex/memories or a client project-memory directory.
function Find-TranscriptSources([string]$repositoryRoot) {
    # $HOME is an automatic variable in PowerShell, so use a distinct name.
    $userHome = $env:USERPROFILE
    if (-not $userHome) { $userHome = $env:HOME }
    if (-not $userHome) { return @() }

    $sources = @()

    $claudeProjects = Join-Path (Join-Path $userHome '.claude') 'projects'
    if (Test-Path -LiteralPath $claudeProjects -PathType Container) {
        # Claude Code names a project directory after the repository path.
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
        # Codex stores sessions globally, so these must be filtered by content.
        $sources += [pscustomobject]@{
            Client = 'codex'
            Path = $codexSessions
            ScopedToRepository = $false
        }
    }

    return $sources
}

$resolvedRepositoryRoot = Resolve-RepositoryRoot $RepositoryRoot

# Transcripts are keyed to the main working tree, while topics and history come
# from the current checkout. A linked worktree has a different path, so resolve
# the main one explicitly or auto-discovery finds nothing.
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
$memoryMarker = ($memoryRelative -split '/')[-1]

$sources = @()
if ($TranscriptRoot) {
    foreach ($candidate in $TranscriptRoot) {
        if (Test-Path -LiteralPath $candidate -PathType Container) {
            # An explicitly supplied root is trusted as already scoped. Filtering
            # it again by repository path breaks the common case of running from
            # a worktree, whose path never appears in the transcripts.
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
        if (-not $source.ScopedToRepository) {
            # Transcripts store paths as JSON, so the separators are escaped.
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

        $lineNumber = 0
        $firstAccessLine = 0
        $reads = 0
        $writes = 0
        $topics = @{}

        foreach ($line in [System.IO.File]::ReadLines($file.FullName)) {
            $lineNumber += 1
            if ($line.IndexOf($memoryMarker, [StringComparison]::OrdinalIgnoreCase) -lt 0) { continue }
            if ($line -notmatch $invocationPattern) { continue }
            if ($firstAccessLine -eq 0) { $firstAccessLine = $lineNumber }

            if ($line -match $writeToolPattern) { $writes += 1 }
            elseif ($line -match $readToolPattern) { $reads += 1 }
            else { $reads += 1 }

            foreach ($topicMatch in [regex]::Matches($line, 'topics[\\/]+([A-Za-z0-9._-]+)\.md')) {
                $topicName = $topicMatch.Groups[1].Value
                if ($topics.ContainsKey($topicName)) { $topics[$topicName] = $topics[$topicName] + 1 }
                else { $topics[$topicName] = 1 }
            }
        }

        $sessions += [pscustomobject]@{
            Client = $source.Client
            File = $file.Name
            # A delegated sub-agent run is not a user session. Counting both in
            # one denominator hides how often a person's own session oriented
            # itself through the layer.
            IsSubagent = ($file.FullName -match '[\\/]subagents[\\/]')
            Lines = $lineNumber
            FirstAccessLine = $firstAccessLine
            Reads = $reads
            Writes = $writes
            Topics = $topics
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

$topLevel = @($sessions | Where-Object { -not $_.IsSubagent })
$subagents = @($sessions | Where-Object { $_.IsSubagent })
$subagentsTouched = @($subagents | Where-Object { $_.FirstAccessLine -gt 0 })

$touched = @($topLevel | Where-Object { $_.FirstAccessLine -gt 0 })
$authoring = @($touched | Where-Object { $_.Writes -gt $_.Reads })
$consuming = @($touched | Where-Object { $_.Writes -le $_.Reads })

$topicReads = @{}
foreach ($session in $consuming) {
    foreach ($topicName in $session.Topics.Keys) {
        if ($topicReads.ContainsKey($topicName)) { $topicReads[$topicName] = $topicReads[$topicName] + $session.Topics[$topicName] }
        else { $topicReads[$topicName] = $session.Topics[$topicName] }
    }
}

$topicRoot = Join-Path $resolvedMemoryRoot 'topics'
$topicFiles = @()
if (Test-Path -LiteralPath $topicRoot -PathType Container) {
    $topicFiles = @(Get-ChildItem -LiteralPath $topicRoot -Filter '*.md' -File -Recurse | Sort-Object Name)
}

# Transcripts also quote topic paths from documentation examples. Keep only
# names that exist, or invented topics show up as if they had been read.
$knownTopics = @{}
foreach ($topicFile in $topicFiles) { $knownTopics[$topicFile.BaseName] = $true }
foreach ($topicName in @($topicReads.Keys)) {
    if (-not $knownTopics.ContainsKey($topicName)) { $topicReads.Remove($topicName) }
}

$staleness = @()
foreach ($topicFile in $topicFiles) {
    $metadata = Get-FrontMatter (Get-Content -LiteralPath $topicFile.FullName -Raw -Encoding UTF8)
    if (-not $metadata.ContainsKey('scope') -or -not $metadata['scope']) { continue }
    if (-not $metadata.ContainsKey('last_verified')) { continue }

    $paths = @()
    foreach ($scopeEntry in ($metadata['scope'] -split ';')) {
        $trimmed = $scopeEntry.Trim()
        if (-not $trimmed) { continue }
        if (Test-Path -LiteralPath (Join-Path $resolvedRepositoryRoot $trimmed)) { $paths += $trimmed }
    }
    if ($paths.Count -eq 0) { continue }

    $commits = @(
        & git -C $resolvedRepositoryRoot log --format=%H --since=$($metadata['last_verified']) -- $paths 2>$null
    )
    $staleness += [pscustomobject]@{
        Topic = $topicFile.BaseName
        LastVerified = $metadata['last_verified']
        Scope = ($paths -join ';')
        CommitsSince = $commits.Count
    }
}

# Outcome, not access: how often the layer prevented, was missed, was thin, or
# was wrong. Rows are appended by hand or by an agent during real work.
$ledgerPath = Join-Path $resolvedMemoryRoot 'incidents.md'
$bucketNames = @('prevented', 'unread', 'missing', 'wrong')
$buckets = [ordered]@{}
foreach ($bucketName in $bucketNames) { $buckets[$bucketName] = 0 }
$ledgerRows = 0
if (Test-Path -LiteralPath $ledgerPath -PathType Leaf) {
    foreach ($line in (Get-Content -LiteralPath $ledgerPath -Encoding UTF8)) {
        if ($line -notmatch '^\s*\|') { continue }
        if ($line -match '^\s*\|[\s|:-]*$') { continue }
        foreach ($bucketName in $bucketNames) {
            if ($line -match ('\|\s*' + $bucketName + '\s*\|')) {
                $buckets[$bucketName] += 1
                $ledgerRows += 1
                break
            }
        }
    }
}

$report = [ordered]@{
    memoryRoot = $memoryRelative
    windowDays = $SinceDays
    sources = @($sourceSummaries | ForEach-Object {
        [ordered]@{ client = $_.Client; path = $_.Path; filesInWindow = $_.FilesInWindow; relevant = $_.Relevant }
    })
    sessionsAnalyzed = $topLevel.Count
    sessionsTouchingMemory = $touched.Count
    subagentRuns = $subagents.Count
    subagentRunsTouchingMemory = $subagentsTouched.Count
    consumingSessions = $consuming.Count
    authoringSessions = $authoring.Count
    totalReads = [int](($consuming | Measure-Object -Property Reads -Sum).Sum)
    totalWrites = [int](($sessions | Measure-Object -Property Writes -Sum).Sum)
    topicReads = [ordered]@{}
    neverRead = @()
    staleness = @($staleness | ForEach-Object {
        [ordered]@{ topic = $_.Topic; lastVerified = $_.LastVerified; scope = $_.Scope; commitsSince = $_.CommitsSince }
    })
    incidentLedger = $buckets
    incidentRows = $ledgerRows
}
foreach ($entry in ($topicReads.GetEnumerator() | Sort-Object -Property Value -Descending)) {
    $report.topicReads[$entry.Key] = $entry.Value
}
foreach ($topicFile in $topicFiles) {
    if (-not $topicReads.ContainsKey($topicFile.BaseName)) { $report.neverRead += $topicFile.BaseName }
}

if ($AsJson) {
    $report | ConvertTo-Json -Depth 6
    return
}

Write-Host ''
Write-Host ("Shared-memory usage report: {0} (last {1} day(s))" -f $memoryRelative, $SinceDays)
Write-Host ''
if ($sourceSummaries.Count -eq 0) {
    Write-Host 'No transcript source found. Pass -TranscriptRoot to point at session logs.'
    Write-Host 'Session logs only; never a native-memory directory.'
    return
}
Write-Host 'Transcript sources:'
foreach ($summary in $sourceSummaries) {
    Write-Host ('  {0,-12} {1}' -f $summary.Client, $summary.Path)
    Write-Host ('  {0,-12} {1} file(s) in window, {2} about this repository' -f '', $summary.FilesInWindow, $summary.Relevant)
}

$share = 0.0
if ($topLevel.Count -gt 0) { $share = 100.0 * $touched.Count / $topLevel.Count }
Write-Host ''
Write-Host ('Sessions analyzed:        {0}' -f $topLevel.Count)
Write-Host ('  opened shared memory:   {0} ({1:N1} %)' -f $touched.Count, $share)
Write-Host ('  consuming (read >= write): {0}' -f $consuming.Count)
Write-Host ('  authoring (write > read):  {0}' -f $authoring.Count)
Write-Host ('  accesses: {0} read, {1} write' -f $report.totalReads, $report.totalWrites)
if ($subagents.Count -gt 0) {
    Write-Host ('Delegated sub-agent runs: {0}, of which {1} opened shared memory' -f `
        $subagents.Count, $subagentsTouched.Count)
}

if ($consuming.Count -gt 0) {
    $positions = @($consuming | ForEach-Object { [double]$_.FirstAccessLine / [Math]::Max($_.Lines, 1) } | Sort-Object)
    $median = $positions[[int][Math]::Floor($positions.Count / 2)]
    Write-Host ('  first access at {0:P0} into the session (median)' -f $median)
}

if ($topicReads.Count -gt 0) {
    Write-Host ''
    Write-Host 'Topics reached in consuming sessions:'
    $shown = 0
    foreach ($entry in ($topicReads.GetEnumerator() | Sort-Object -Property Value -Descending)) {
        if ($shown -ge $TopicListLimit) { break }
        Write-Host ('  {0,-42} {1}' -f $entry.Key, $entry.Value)
        $shown += 1
    }
}
if ($report.neverRead.Count -gt 0) {
    Write-Host ''
    Write-Host ('Never reached in this window ({0}):' -f $report.neverRead.Count)
    foreach ($topicName in $report.neverRead) { Write-Host "  $topicName" }
}

if ($staleness.Count -gt 0) {
    Write-Host ''
    Write-Host 'Verification age against churn in the scope of each topic:'
    Write-Host ('  {0,-42} {1,-12} {2}' -f 'topic', 'verified', 'commits since')
    foreach ($row in ($staleness | Sort-Object -Property CommitsSince -Descending)) {
        Write-Host ('  {0,-42} {1,-12} {2}' -f $row.Topic, $row.LastVerified, $row.CommitsSince)
    }
    Write-Host ''
    Write-Host 'High churn with an old verification date means the topic probably lies.'
}

Write-Host ''
if (-not (Test-Path -LiteralPath $ledgerPath -PathType Leaf)) {
    Write-Host 'Incident ledger: absent. Access is not value; without outcomes this'
    Write-Host 'report cannot say whether the layer repays its maintenance.'
}
elseif ($ledgerRows -eq 0) {
    Write-Host 'Incident ledger: present but empty. Honest, but it answers nothing yet.'
}
else {
    Write-Host ('Incident ledger ({0} row(s)):' -f $ledgerRows)
    foreach ($entry in $buckets.GetEnumerator()) {
        Write-Host ('  {0,-12} {1}' -f $entry.Key, $entry.Value)
    }
    if ($buckets['prevented'] -eq 0) {
        Write-Host '  prevented is still zero: nothing yet shows the layer paying for itself.'
    }
}

Write-Host ''
Write-Host 'Counts only: no transcript content is read into this report.'
