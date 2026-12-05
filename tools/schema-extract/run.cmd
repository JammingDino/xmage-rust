@echo off
rem Build the extractor and regenerate the wire schema.
rem Usage: run.cmd <libDir> [out.json]
rem   libDir   directory with the server jars (e.g. vendor\mage-server\lib)
rem   out.json defaults to ..\..\schema\xmage-wire.json (relative to this script)
rem Env: MVN (default: mvn on PATH), JAVA_HOME (default: java on PATH).
rem Normally driven by `xmage-sync schema`.
setlocal
set HERE=%~dp0
set LIB=%~1
if "%LIB%"=="" (
  echo usage: run.cmd ^<libDir^> [out.json] 1>&2
  exit /b 2
)
set OUT=%~2
if "%OUT%"=="" set OUT=%HERE%..\..\schema\xmage-wire.json
if "%MVN%"=="" set MVN=mvn
set JAVA=java
if not "%JAVA_HOME%"=="" set JAVA=%JAVA_HOME%\bin\java
call "%MVN%" -q -B -f "%HERE%pom.xml" package || exit /b 1
"%JAVA%" -jar "%HERE%target\schema-extract.jar" "%LIB%" "%OUT%"
