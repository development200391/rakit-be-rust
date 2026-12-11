[CmdletBinding()]
param(
    [string]$RepositoryRoot,
    [string]$MemoryRoot,
    [int]$HighVolatilityMaxAgeDays = 30,
    [int]$MediumVolatilityMaxAgeDays = 90
)

$ErrorActionPreference = 'Stop'
$script:failures = 0
$script:warnings = 0

function Write-Pass([string]$message) {
    Write-Host "[PASS] $message" -ForegroundColor Green
}

function Write-Warn([string]$message) {
    $script:warnings += 1
    Write-Host "[WARN] $message" -ForegroundColor Yellow
}

function Write-Fail([string]$message) {
    $script:failures += 1
    Write-Host "[FAIL] $message" -ForegroundColor Red
}

function Join-PathSegments([string]$basePath, [string[]]$segments) {
    $result = $basePath
    foreach ($segment in $segments) {
        $result = Join-Path $result $segment
    }
    return $result
}

function Get-RelativeDisplayPath([string]$path) {
    if ($path.StartsWith($script:resolvedRepositoryRoot, [StringComparison]::OrdinalIgnoreCase)) {
        return $path.Substring($script:resolvedRepositoryRoot.Length).TrimStart('\', '/').Replace('\', '/')
    }
    return $path
}

function Get-FrontMatter([string]$content, [string]$displayPath) {
    $match = [regex]::Match(
        $content,
        '\A---\r?\n(?<frontmatter>.*?)\r?\n---(?:\r?\n|$)',
        [System.Text.RegularExpressions.RegexOptions]::Singleline
    )
    if (-not $match.Success) {
        Write-Fail "$displayPath is missing YAML frontmatter"
        return $null
    }

    $metadata = @{}
    foreach ($line in ($match.Groups['frontmatter'].Value -split '\r?\n')) {
        if ($line -match '^\s*([A-Za-z][A-Za-z0-9_-]*):\s*(.*?)\s*$') {
            $key = $Matches[1]
            $value = $Matches[2].Trim()
            if (
                $value.Length -ge 2 -and
                (($value.StartsWith("'") -and $value.EndsWith("'")) -or
                ($value.StartsWith('"') -and $value.EndsWith('"')))
            ) {
                $value = $value.Substring(1, $value.Length - 2)
            }
            $metadata[$key] = $value
        }
    }

    return $metadata
}

function Test-RequiredMetadata(
    [hashtable]$metadata,
    [string[]]$requiredFields,
    [string]$displayPath
) {
    foreach ($field in $requiredFields) {
        if (-not $metadata.ContainsKey($field) -or [string]::IsNullOrWhiteSpace($metadata[$field])) {
            Write-Fail "$displayPath is missing frontmatter field '$field'"
        }
    }
}

if ($RepositoryRoot) {
    $script:resolvedRepositoryRoot = (Resolve-Path -LiteralPath $RepositoryRoot).Path
}
else {
    $gitRoot = (& git rev-parse --show-toplevel 2>$null | Out-String).Trim()
    if ($LASTEXITCODE -ne 0 -or -not $gitRoot) {
        throw 'Run this script inside a Git repository or pass -RepositoryRoot.'
    }
    $script:resolvedRepositoryRoot = (Resolve-Path -LiteralPath $gitRoot).Path
}

if ($MemoryRoot) {
    if ([System.IO.Path]::IsPathRooted($MemoryRoot)) {
        $resolvedMemoryRoot = [System.IO.Path]::GetFullPath($MemoryRoot)
    }
    else {
        $resolvedMemoryRoot = [System.IO.Path]::GetFullPath(
            (Join-Path $script:resolvedRepositoryRoot $MemoryRoot)
        )
    }
}
else {
    $resolvedMemoryRoot = Join-PathSegments $script:resolvedRepositoryRoot @('docs', 'agent-memory')
}

$indexPath = Join-Path $resolvedMemoryRoot 'MEMORY.md'
$topicRoot = Join-Path $resolvedMemoryRoot 'topics'

foreach ($requiredPath in @($indexPath, $topicRoot)) {
    if (Test-Path -LiteralPath $requiredPath) {
        Write-Pass "$(Get-RelativeDisplayPath $requiredPath) exists"
    }
    else {
        Write-Fail "$(Get-RelativeDisplayPath $requiredPath) is missing"
    }
}

if (-not (Test-Path -LiteralPath $indexPath -PathType Leaf)) {
    Write-Host "`nCross-agent memory has $script:failures failure(s)." -ForegroundColor Red
    exit 1
}

$indexContent = Get-Content -LiteralPath $indexPath -Raw -Encoding UTF8
$indexDisplayPath = Get-RelativeDisplayPath $indexPath
$indexMetadata = Get-FrontMatter $indexContent $indexDisplayPath
if ($indexMetadata) {
    Test-RequiredMetadata $indexMetadata @('name', 'description', 'type') $indexDisplayPath
    if ($indexMetadata.ContainsKey('type') -and $indexMetadata['type'] -ne 'index') {
        Write-Fail "$indexDisplayPath frontmatter type must be 'index'"
    }
}

$topicFiles = @()
if (Test-Path -LiteralPath $topicRoot -PathType Container) {
    $topicFiles = @(
        Get-ChildItem -LiteralPath $topicRoot -Filter '*.md' -File -Recurse |
            Sort-Object FullName
    )
}
if ($topicFiles.Count -eq 0) {
    Write-Fail 'Cross-agent memory has no topic files'
}

$allowedTypes = @('project', 'pattern', 'gotcha', 'decision', 'reference')
$allowedStatuses = @('active', 'historical', 'superseded')
$allowedVolatility = @('low', 'medium', 'high')
$topicRecords = @()
$topicNames = @{}
$topicsWithEvidence = 0

# A usable evidence locator names something another agent can re-open: a scheme
# such as git:/test:/ci:, a commit or run identifier, a URL, a command, a
# repository path or file, or a recorded owner decision. Generic phrasing such
# as "project knowledge" or "team consensus" is not a locator.
$evidenceLocatorPattern = '(?i)(?:' + (@(
    '\b(?:git|commit|test|tests|ci|run|pr|issue|api|db|database|runtime|deploy)\s*[:#]',
    '\bowner\s+(?:decision|confirmation|approval)',
    'https?://',
    '\b[0-9a-f]{7,40}\b',
    '\b\d{6,}\b',
    '\b(?:git|gh|pytest|npm|pnpm|make|docker|psql|curl)\s+[a-z]',
    '[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+',
    '[A-Za-z0-9_.-]+\.(?:md|py|ts|tsx|js|jsx|json|ya?ml|toml|ps1|sh|sql|cfg|ini|env|txt)\b'
) -join '|') + ')'

foreach ($topicFile in $topicFiles) {
    $displayPath = Get-RelativeDisplayPath $topicFile.FullName
    $content = Get-Content -LiteralPath $topicFile.FullName -Raw -Encoding UTF8
    $metadata = Get-FrontMatter $content $displayPath
    if (-not $metadata) {
        continue
    }

    Test-RequiredMetadata $metadata @(
        'name',
        'description',
        'type',
        'status',
        'volatility',
        'last_verified',
        'verified_against'
    ) $displayPath

    if ($metadata.ContainsKey('name')) {
        if ($metadata['name'] -ne $topicFile.BaseName) {
            Write-Fail "$displayPath name must match file name '$($topicFile.BaseName)'"
        }
        $nameKey = $metadata['name'].ToLowerInvariant()
        if ($topicNames.ContainsKey($nameKey)) {
            Write-Fail "$displayPath duplicates topic name '$($metadata['name'])'"
        }
        else {
            $topicNames[$nameKey] = $displayPath
        }
    }
    if ($metadata.ContainsKey('type') -and $metadata['type'] -notin $allowedTypes) {
        Write-Fail "$displayPath has unsupported type '$($metadata['type'])'"
    }
    if ($metadata.ContainsKey('status') -and $metadata['status'] -notin $allowedStatuses) {
        Write-Fail "$displayPath has unsupported status '$($metadata['status'])'"
    }
    if ($metadata.ContainsKey('volatility') -and $metadata['volatility'] -notin $allowedVolatility) {
        Write-Fail "$displayPath has unsupported volatility '$($metadata['volatility'])'"
    }

    if ($metadata.ContainsKey('last_verified')) {
        $verifiedDate = [DateTime]::MinValue
        $parsed = [DateTime]::TryParseExact(
            $metadata['last_verified'],
            'yyyy-MM-dd',
            [System.Globalization.CultureInfo]::InvariantCulture,
            [System.Globalization.DateTimeStyles]::AssumeUniversal,
            [ref]$verifiedDate
        )
        if (-not $parsed) {
            Write-Fail "$displayPath last_verified must use YYYY-MM-DD"
        }
        elseif ($verifiedDate.Date -gt [DateTime]::UtcNow.Date) {
            Write-Fail "$displayPath last_verified is in the future"
        }
        elseif ($metadata['status'] -eq 'active') {
            $ageDays = [int]([DateTime]::UtcNow.Date - $verifiedDate.Date).TotalDays
            if ($metadata['volatility'] -eq 'high' -and $ageDays -gt $HighVolatilityMaxAgeDays) {
                Write-Warn "$displayPath high-volatility verification is $ageDays days old"
            }
            elseif ($metadata['volatility'] -eq 'medium' -and $ageDays -gt $MediumVolatilityMaxAgeDays) {
                Write-Warn "$displayPath medium-volatility verification is $ageDays days old"
            }
        }
    }

    if ($metadata.ContainsKey('verified_against')) {
        if ($metadata['verified_against'] -match $evidenceLocatorPattern) {
            $topicsWithEvidence += 1
        }
        else {
            Write-Warn "$displayPath verified_against names no re-openable evidence locator"
        }
    }

    if ($content -match 'FILL BEFORE SHARING|\bTODO\b') {
        Write-Warn "$displayPath still contains memory placeholders"
    }

    $relativeUnderTopics = $topicFile.FullName.Substring($topicRoot.Length).TrimStart('\', '/')
    $topicRecords += [pscustomobject]@{
        File = $topicFile
        Content = $content
        Metadata = $metadata
        RelativeLink = "topics/$($relativeUnderTopics.Replace('\', '/'))"
        DisplayPath = $displayPath
    }
}

foreach ($record in $topicRecords) {
    $metadata = $record.Metadata
    if ($metadata.ContainsKey('status') -and $metadata['status'] -eq 'superseded') {
        if (-not $metadata.ContainsKey('superseded_by') -or [string]::IsNullOrWhiteSpace($metadata['superseded_by'])) {
            Write-Fail "$($record.DisplayPath) must name superseded_by"
        }
        elseif (-not $topicNames.ContainsKey($metadata['superseded_by'].ToLowerInvariant())) {
            Write-Fail "$($record.DisplayPath) superseded_by '$($metadata['superseded_by'])' does not exist"
        }
    }
}

$linkedTopics = @{}
$topicLinkMatches = [regex]::Matches(
    $indexContent,
    '\]\((?<path>topics/[A-Za-z0-9._/-]+\.md)(?:#[^)]+)?\)'
)
foreach ($linkMatch in $topicLinkMatches) {
    $relativeLink = $linkMatch.Groups['path'].Value
    $linkKey = $relativeLink.ToLowerInvariant()
    if ($linkedTopics.ContainsKey($linkKey)) {
        Write-Warn "$indexDisplayPath links '$relativeLink' more than once"
    }
    $linkedTopics[$linkKey] = $true
    $targetPath = Join-PathSegments $resolvedMemoryRoot ($relativeLink -split '/')
    if (-not (Test-Path -LiteralPath $targetPath -PathType Leaf)) {
        Write-Fail "$indexDisplayPath links missing topic '$relativeLink'"
    }
}
foreach ($record in $topicRecords) {
    if (-not $linkedTopics.ContainsKey($record.RelativeLink.ToLowerInvariant())) {
        Write-Fail "$indexDisplayPath does not link '$($record.RelativeLink)'"
    }
}

$memoryMarkdownFiles = @((Get-Item -LiteralPath $indexPath)) + @($topicFiles)
$secretPatterns = @(
    '-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----',
    '(?<![A-Za-z0-9])gh[pousr]_[A-Za-z0-9]{20,}',
    '(?<![A-Za-z0-9])sk-[A-Za-z0-9_-]{20,}',
    '(?<![A-Za-z0-9])xox[baprs]-[A-Za-z0-9-]{20,}'
)
$nativeMemoryPathPatterns = @(
    '(?i)[\\/]\.codex[\\/]memories[\\/]',
    '(?i)[\\/]\.claude[\\/]projects[\\/][^\r\n]+[\\/]memory(?:[\\/]|$)'
)

foreach ($memoryFile in $memoryMarkdownFiles) {
    $displayPath = Get-RelativeDisplayPath $memoryFile.FullName
    $content = Get-Content -LiteralPath $memoryFile.FullName -Raw -Encoding UTF8
    foreach ($secretPattern in $secretPatterns) {
        if ($content -match $secretPattern) {
            Write-Fail "$displayPath appears to contain a credential or private key"
            break
        }
    }
    foreach ($nativePathPattern in $nativeMemoryPathPatterns) {
        if ($content -match $nativePathPattern) {
            Write-Fail "$displayPath contains an absolute client-native memory path"
            break
        }
    }
}

$starterRecords = @($topicRecords | Where-Object { $_.Metadata['name'] -eq 'getting-started' })
if ($starterRecords.Count -gt 0 -and $topicRecords.Count -gt $starterRecords.Count) {
    Write-Warn 'Starter topic getting-started is redundant once real project topics exist'
}

# Structure can be valid while the layer still carries no project knowledge.
# Say so, because a green structural result is not evidence of usable memory.
if ($topicRecords.Count -gt 0 -and $topicsWithEvidence -eq 0) {
    Write-Warn 'No topic cites re-openable evidence; bootstrap this layer from verified project sources'
}

$activeCount = @($topicRecords | Where-Object { $_.Metadata['status'] -eq 'active' }).Count
$historicalCount = @($topicRecords | Where-Object { $_.Metadata['status'] -eq 'historical' }).Count
$supersededCount = @($topicRecords | Where-Object { $_.Metadata['status'] -eq 'superseded' }).Count
Write-Host ''
Write-Host ("Coverage: {0} topic(s): {1} active, {2} historical, {3} superseded; {4} cite evidence." -f `
    $topicRecords.Count, $activeCount, $historicalCount, $supersededCount, $topicsWithEvidence)

if ($script:failures -gt 0) {
    Write-Host "`nCross-agent memory has $script:failures failure(s) and $script:warnings warning(s)." -ForegroundColor Red
    exit 1
}

Write-Host "`nCross-agent memory is valid with $script:warnings warning(s)." -ForegroundColor Green
