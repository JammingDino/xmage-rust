@echo off
rem Java-side interop check for xmage-proto encodings. Usage: check.cmd <dumpDir> <libDir>
rem   libDir: directory with the server jars (e.g. vendor\mage-server\lib)
setlocal
set HERE=%~dp0
set LIB=%~2
if "%LIB%"=="" (
  echo usage: check.cmd ^<dumpDir^> ^<libDir^> 1>&2
  exit /b 2
)
set JAVA=java
if not "%JAVA_HOME%"=="" set JAVA=%JAVA_HOME%\bin\java
"%JAVA%" -cp "%HERE%target\schema-extract.jar;%LIB%\*" org.xmage.rust.schema.ReadCheck "%~1"
