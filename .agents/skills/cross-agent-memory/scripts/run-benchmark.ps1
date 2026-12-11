[CmdletBinding()]
param(
    [string]$RepositoryRoot,
    [string]$MemoryRoot,
    [string]$QuestionSet,
    [string[]]$InstructionFile = @('AGENTS.md', 'CLAUDE.md', 'GEMINI.md'),
    [int]$StemLength = 6,
    [int]$TopK = 3,
    [double]$MinRecallAtK = -1,
    [switch]$AsJson
)

# Measures whether deterministic routing finds the topic that holds the answer.
# It evaluates the retrieval substrate only: index descriptions, cue anchors,
# topic bodies, and a rebuildable lexical index. No model is in the loop, so the
# result is identical on every harness and reproducible on every run. Use it as
# the gate before adopting vector or graph retrieval: only failures measured
# here justify that cost.

$ErrorActionPreference = 'Stop'

# Report numbers must be comparable across machines and CI runners, so do not
# let the host locale decide the decimal separator.
[System.Threading.Thread]::CurrentThread.CurrentCulture =
    [System.Globalization.CultureInfo]::InvariantCulture

$stopWords = @(
    'the', 'and', 'for', 'are', 'was', 'were', 'this', 'that', 'with', 'from',
    'what', 'when', 'where', 'which', 'how', 'why', 'does', 'did', 'has', 'have',
    'can', 'should', 'would', 'must', 'not', 'any', 'all', 'our', 'its', 'his',
    'her', 'they', 'them', 'then', 'than', 'into', 'onto', 'about'
)

function Get-Stems([string]$text) {
    if ([string]::IsNullOrWhiteSpace($text)) {
        return @()
    }
    $lower = $text.ToLowerInvariant()
    $rawTokens = [regex]::Split($lower, '[^\p{L}\p{Nd}_]+')
    $stems = New-Object System.Collections.Generic.List[string]
    foreach ($token in $rawTokens) {
        if ($token.Length -lt 3) { continue }
        if ($stopWords -contains $token) { continue }
        if ($token.Length -gt $StemLength) {
            $stems.Add($token.Substring(0, $StemLength))
        }
        else {
            $stems.Add($token)
        }
    }
    return $stems.ToArray()
}

function Get-FrontMatter([string]$content) {
    $match = [regex]::Match(
        $content,
        '\A---\r?\n(?<frontmatter>.*?)\r?\n---(?:\r?\n|$)',
        [System.Text.RegularExpressions.RegexOptions]::Singleline
    )
    $metadata = @{}
    if (-not $match.Success) {
        return $metadata
    }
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

function Get-TermFrequency([string[]]$stems) {
    $frequency = @{}
    foreach ($stem in $stems) {
        if ($frequency.ContainsKey($stem)) {
            $frequency[$stem] = $frequency[$stem] + 1
        }
        else {
            $frequency[$stem] = 1
        }
    }
    return $frequency
}

function Get-OverlapScore([string[]]$queryStems, [hashtable]$documentFrequency) {
    # Distinct query stems present in the document. Deliberately not weighted:
    # routing metadata is short, so raw coverage is the honest signal.
    $score = 0.0
    foreach ($stem in ($queryStems | Select-Object -Unique)) {
        if ($documentFrequency.ContainsKey($stem)) {
            $score += 1.0
        }
    }
    return $score
}

function Get-Bm25Score(
    [string[]]$queryStems,
    [hashtable]$documentFrequency,
    [int]$documentLength,
    [hashtable]$documentFrequencyByStem,
    [int]$documentCount,
    [double]$averageLength
) {
    $k1 = 1.5
    $b = 0.75
    $score = 0.0
    foreach ($stem in ($queryStems | Select-Object -Unique)) {
        if (-not $documentFrequency.ContainsKey($stem)) { continue }
        $df = 0
        if ($documentFrequencyByStem.ContainsKey($stem)) {
            $df = $documentFrequencyByStem[$stem]
        }
        if ($df -eq 0) { continue }
        $idf = [Math]::Log(1.0 + (($documentCount - $df + 0.5) / ($df + 0.5)))
        $tf = [double]$documentFrequency[$stem]
        $denominator = $tf + ($k1 * (1.0 - $b + ($b * ($documentLength / $averageLength))))
        $score += $idf * (($tf * ($k1 + 1.0)) / $denominator)
    }
    return $score
}

if ($RepositoryRoot) {
    $resolvedRepositoryRoot = (Resolve-Path -LiteralPath $RepositoryRoot).Path
}
else {
    $gitRoot = (& git rev-parse --show-toplevel 2>$null | Out-String).Trim()
    if ($LASTEXITCODE -ne 0 -or -not $gitRoot) {
        throw 'Run this script inside a Git repository or pass -RepositoryRoot.'
    }
    $resolvedRepositoryRoot = (Resolve-Path -LiteralPath $gitRoot).Path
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

$indexPath = Join-Path $resolvedMemoryRoot 'MEMORY.md'
$topicRoot = Join-Path $resolvedMemoryRoot 'topics'
if (-not (Test-Path -LiteralPath $indexPath -PathType Leaf)) {
    throw "Shared memory index is missing: $indexPath"
}
if (-not $QuestionSet) {
    $QuestionSet = Join-Path (Join-Path $resolvedMemoryRoot 'benchmark') 'questions.json'
}
if (-not (Test-Path -LiteralPath $QuestionSet -PathType Leaf)) {
    throw "Question set is missing: $QuestionSet"
}

$indexContent = Get-Content -LiteralPath $indexPath -Raw -Encoding UTF8
# Windows PowerShell 5.1 emits a deserialized JSON array as one pipeline object,
# so assign before wrapping or the whole set collapses into a single element.
$parsedQuestions = ConvertFrom-Json (Get-Content -LiteralPath $QuestionSet -Raw -Encoding UTF8)
$questions = @($parsedQuestions)
if ($questions.Count -eq 0) {
    throw 'Question set contains no questions.'
}

# Routing metadata per topic: the index line that links it, its name, and its
# optional cue anchors. Body text is kept separate so each configuration can be
# scored independently.
$topics = @()
foreach ($topicFile in @(Get-ChildItem -LiteralPath $topicRoot -Filter '*.md' -File -Recurse | Sort-Object FullName)) {
    $content = Get-Content -LiteralPath $topicFile.FullName -Raw -Encoding UTF8
    $metadata = Get-FrontMatter $content
    $name = $topicFile.BaseName
    if ($metadata.ContainsKey('name') -and $metadata['name']) {
        $name = $metadata['name']
    }

    $indexLine = ''
    foreach ($line in ($indexContent -split '\r?\n')) {
        if ($line -match [regex]::Escape("topics/$($topicFile.Name)")) {
            $indexLine = $line
            break
        }
    }

    $description = ''
    if ($metadata.ContainsKey('description')) { $description = $metadata['description'] }
    $cues = ''
    foreach ($field in @('keywords', 'scope', 'aliases', 'entities')) {
        if ($metadata.ContainsKey($field)) { $cues += ' ' + $metadata[$field] }
    }

    $bodyStems = Get-Stems $content
    $topics += [pscustomobject]@{
        Name = $name
        IndexStems = Get-TermFrequency (Get-Stems "$indexLine $name $description")
        CueStems = Get-TermFrequency (Get-Stems "$indexLine $name $description $cues")
        BodyFrequency = Get-TermFrequency $bodyStems
        BodyLength = $bodyStems.Count
        Content = $content
    }
}
if ($topics.Count -eq 0) {
    throw 'Shared memory has no topics to evaluate.'
}

$documentFrequencyByStem = @{}
foreach ($topic in $topics) {
    foreach ($stem in $topic.BodyFrequency.Keys) {
        if ($documentFrequencyByStem.ContainsKey($stem)) {
            $documentFrequencyByStem[$stem] = $documentFrequencyByStem[$stem] + 1
        }
        else {
            $documentFrequencyByStem[$stem] = 1
        }
    }
}
$averageLength = 1.0
$totalLength = 0
foreach ($topic in $topics) { $totalLength += $topic.BodyLength }
if ($topics.Count -gt 0 -and $totalLength -gt 0) {
    $averageLength = [double]$totalLength / $topics.Count
}

$instructionStems = @{}
$instructionFilesFound = @()
foreach ($candidate in $InstructionFile) {
    $candidatePath = Join-Path $resolvedRepositoryRoot $candidate
    if (Test-Path -LiteralPath $candidatePath -PathType Leaf) {
        $instructionFilesFound += $candidate
        $text = Get-Content -LiteralPath $candidatePath -Raw -Encoding UTF8
        foreach ($stem in (Get-Stems $text)) { $instructionStems[$stem] = $true }
    }
}

$configurations = @('index', 'index+cues', 'index+cues+body', 'bm25')
$results = @{}
foreach ($configuration in $configurations) {
    $results[$configuration] = [pscustomobject]@{
        Hits1 = 0
        HitsK = 0
        ReciprocalRankSum = 0.0
        Answerable = 0
        CorrectionsReachable = 0
        CorrectionsTotal = 0
        AnswerableTopScoreSum = 0.0
        AbstainTopScoreSum = 0.0
        AbstainCount = 0
        Misses = @()
    }
}
$instructionCoverageSum = 0.0
$questionCount = 0

foreach ($question in $questions) {
    $text = [string]$question.question
    if ([string]::IsNullOrWhiteSpace($text)) {
        throw "Question '$($question.id)' has no question text."
    }
    $queryStems = @(Get-Stems $text | Select-Object -Unique)
    if ($queryStems.Count -eq 0) {
        throw "Question '$($question.id)' produced no searchable terms."
    }
    $questionCount += 1

    $covered = 0
    foreach ($stem in $queryStems) {
        if ($instructionStems.ContainsKey($stem)) { $covered += 1 }
    }
    $instructionCoverageSum += ([double]$covered / $queryStems.Count)

    $expected = @()
    if ($question.PSObject.Properties.Name -contains 'expect_topics' -and $question.expect_topics) {
        $expected = @($question.expect_topics)
    }
    $mustContain = @()
    if ($question.PSObject.Properties.Name -contains 'must_contain' -and $question.must_contain) {
        $mustContain = @($question.must_contain)
    }

    foreach ($configuration in $configurations) {
        $scored = foreach ($topic in $topics) {
            $score = 0.0
            switch ($configuration) {
                'index' { $score = Get-OverlapScore $queryStems $topic.IndexStems }
                'index+cues' { $score = Get-OverlapScore $queryStems $topic.CueStems }
                'index+cues+body' {
                    $score = (Get-OverlapScore $queryStems $topic.CueStems) +
                        (0.5 * (Get-OverlapScore $queryStems $topic.BodyFrequency))
                }
                'bm25' {
                    $score = Get-Bm25Score `
                        $queryStems `
                        $topic.BodyFrequency `
                        $topic.BodyLength `
                        $documentFrequencyByStem `
                        $topics.Count `
                        $averageLength
                }
            }
            [pscustomobject]@{ Name = $topic.Name; Score = $score; Content = $topic.Content }
        }
        $ranked = @($scored | Sort-Object -Property @{ Expression = 'Score'; Descending = $true }, @{ Expression = 'Name'; Descending = $false })
        $topScore = 0.0
        if ($ranked.Count -gt 0) { $topScore = $ranked[0].Score }
        $result = $results[$configuration]

        if ($expected.Count -eq 0) {
            $result.AbstainCount += 1
            $result.AbstainTopScoreSum += $topScore
            continue
        }

        $result.Answerable += 1
        $result.AnswerableTopScoreSum += $topScore

        $rank = 0
        for ($position = 0; $position -lt $ranked.Count; $position++) {
            if ($ranked[$position].Score -le 0) { break }
            if ($expected -contains $ranked[$position].Name) {
                $rank = $position + 1
                break
            }
        }
        if ($rank -eq 1) { $result.Hits1 += 1 }
        if ($rank -ge 1) { $result.ReciprocalRankSum += (1.0 / $rank) }
        if ($rank -ge 1 -and $rank -le $TopK) {
            $result.HitsK += 1
        }
        else {
            # Outside the retrieval window is what an agent would actually miss,
            # so report that rather than only the topics that scored nothing.
            $rankLabel = 'unranked'
            if ($rank -ge 1) { $rankLabel = "rank $rank" }
            $result.Misses += "$($question.id) [$rankLabel, expected $($expected -join ',')]"
        }

        if ($mustContain.Count -gt 0) {
            $result.CorrectionsTotal += 1
            $window = @($ranked | Select-Object -First $TopK)
            $allFound = $true
            foreach ($needle in $mustContain) {
                $found = $false
                foreach ($candidate in $window) {
                    if ($candidate.Score -gt 0 -and $candidate.Content -match [regex]::Escape($needle)) {
                        $found = $true
                        break
                    }
                }
                if (-not $found) { $allFound = $false }
            }
            if ($allFound) { $result.CorrectionsReachable += 1 }
        }
    }
}

$report = [ordered]@{
    memoryRoot = $resolvedMemoryRoot.Substring($resolvedRepositoryRoot.Length).TrimStart('\', '/').Replace('\', '/')
    topics = $topics.Count
    questions = $questionCount
    topK = $TopK
    stemLength = $StemLength
    instructionFiles = $instructionFilesFound
    instructionTermCoverage = [Math]::Round(($instructionCoverageSum / $questionCount), 3)
    configurations = [ordered]@{}
}

foreach ($configuration in $configurations) {
    $result = $results[$configuration]
    $answerable = [Math]::Max($result.Answerable, 1)
    $configurationReport = [ordered]@{
        recallAt1 = [Math]::Round(([double]$result.Hits1 / $answerable), 3)
        recallAtK = [Math]::Round(([double]$result.HitsK / $answerable), 3)
        mrr = [Math]::Round(($result.ReciprocalRankSum / $answerable), 3)
        meanTopScoreAnswerable = [Math]::Round(($result.AnswerableTopScoreSum / $answerable), 2)
        meanTopScoreAbstain = 0.0
        correctionReachability = 'n/a'
        misses = $result.Misses
    }
    if ($result.AbstainCount -gt 0) {
        $configurationReport.meanTopScoreAbstain =
            [Math]::Round(($result.AbstainTopScoreSum / $result.AbstainCount), 2)
    }
    if ($result.CorrectionsTotal -gt 0) {
        $configurationReport.correctionReachability =
            "$($result.CorrectionsReachable)/$($result.CorrectionsTotal)"
    }
    $report.configurations[$configuration] = $configurationReport
}

if ($AsJson) {
    $report | ConvertTo-Json -Depth 6
}
else {
    Write-Host ''
    Write-Host ("Shared-memory routing benchmark: {0} topic(s), {1} question(s), top-{2}" -f `
        $report.topics, $report.questions, $TopK)
    if ($instructionFilesFound.Count -gt 0) {
        Write-Host ("Baseline: instructions alone ({0}) cover {1:P0} of question terms" -f `
            ($instructionFilesFound -join ', '), $report.instructionTermCoverage)
    }
    else {
        Write-Host 'Baseline: no repository instruction file found'
    }
    Write-Host ''
    Write-Host ('{0,-18} {1,9} {2,9} {3,7} {4,10} {5,8} {6,12}' -f `
        'configuration', 'recall@1', "recall@$TopK", 'mrr', 'score:ans', 'abstain', 'corrections')
    Write-Host ('-' * 80)
    foreach ($configuration in $configurations) {
        $row = $report.configurations[$configuration]
        Write-Host ('{0,-18} {1,9:N3} {2,9:N3} {3,7:N3} {4,10:N2} {5,8:N2} {6,12}' -f `
            $configuration, $row.recallAt1, $row.recallAtK, $row.mrr,
            $row.meanTopScoreAnswerable, $row.meanTopScoreAbstain, $row.correctionReachability)
    }
    Write-Host ''
    Write-Host 'score:ans and abstain are mean top-1 scores. They must separate for'
    Write-Host 'deterministic routing to abstain instead of guessing a topic.'

    $bestConfiguration = $configurations[$configurations.Count - 1]
    $bestMisses = $report.configurations[$bestConfiguration].misses
    foreach ($configuration in $configurations) {
        if ($report.configurations[$configuration].misses.Count -lt $bestMisses.Count) {
            $bestConfiguration = $configuration
            $bestMisses = $report.configurations[$configuration].misses
        }
    }
    if ($bestMisses.Count -gt 0) {
        Write-Host ''
        Write-Host ("Unrouted even by best configuration ({0}):" -f $bestConfiguration)
        foreach ($miss in $bestMisses) { Write-Host "  - $miss" }
    }
    Write-Host ''
    Write-Host 'No model is in the loop: this measures the deterministic substrate only.'
}

if ($MinRecallAtK -ge 0) {
    $achieved = 0.0
    foreach ($configuration in $configurations) {
        $candidate = [double]$report.configurations[$configuration].recallAtK
        if ($candidate -gt $achieved) { $achieved = $candidate }
    }
    if ($achieved -lt $MinRecallAtK) {
        Write-Host ("`nBest recall@{0} {1:N3} is below the required {2:N3}." -f `
            $TopK, $achieved, $MinRecallAtK) -ForegroundColor Red
        exit 1
    }
}
