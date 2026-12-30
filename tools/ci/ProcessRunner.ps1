# Bounded owned-process execution for Windows PowerShell 5.1 and PowerShell 7.
function Invoke-VerifiedProcess {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string] $FilePath,
        [Parameter(Mandatory)][string[]] $ArgumentList,
        [Parameter(Mandatory)][string] $WorkingDirectory,
        [Parameter(Mandatory)][string] $StdoutPath,
        [Parameter(Mandatory)][string] $StderrPath,
        [Parameter(Mandatory)][int] $TimeoutMilliseconds
    )
    $ownedProcess = Start-Process -FilePath $FilePath -ArgumentList $ArgumentList `
        -WorkingDirectory $WorkingDirectory -WindowStyle Hidden -PassThru `
        -RedirectStandardOutput $StdoutPath -RedirectStandardError $StderrPath
    try {
        # Cache the actual handle while it is available. Windows PowerShell can
        # otherwise return a null ExitCode after WaitForExit; [int]$null is zero.
        $null = $ownedProcess.Handle
        if (-not $ownedProcess.WaitForExit($TimeoutMilliseconds)) {
            if (-not $ownedProcess.HasExited) { $ownedProcess.Kill() }
            $ownedProcess.WaitForExit()
            throw 'Owned process exceeded its verification timeout.'
        }
        $ownedProcess.WaitForExit() # Flush redirected output.
        $result = $ownedProcess.ExitCode
        if ($null -eq $result) { throw 'Owned process exit code unavailable; verification failed closed.' }
        return [int]$result
    }
    finally { $ownedProcess.Dispose() }
}
