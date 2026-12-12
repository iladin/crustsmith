      *> GnuCOBOL 3.1.2: SIGSEGV in the COMPUTE after CALLing an INITIAL
      *> program from the same source file (cobc -x initial-compute.cbl).
      *> Found by crustsmith; split the two programs into two files and it
      *> runs. crustsmith only emits IS INITIAL with --known-bugs.
       IDENTIFICATION DIVISION.
       PROGRAM-ID. MAINP.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
            01 X PIC X(4) VALUE "AB".
            01 B PIC 9(3) VALUE 5.
       PROCEDURE DIVISION.
            CALL "SUBP" USING X.
            COMPUTE B = B + 1.
            DISPLAY B X.
            STOP RUN.
       END PROGRAM MAINP.
       IDENTIFICATION DIVISION.
       PROGRAM-ID. SUBP IS INITIAL PROGRAM.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       LINKAGE SECTION.
            01 LK PIC X(4).
       PROCEDURE DIVISION USING LK.
            GOBACK.
       END PROGRAM SUBP.
