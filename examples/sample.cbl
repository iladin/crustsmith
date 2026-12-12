       IDENTIFICATION DIVISION.
       PROGRAM-ID. COBRAND-00000042-22.
      *> crustsmith seed=42
       ENVIRONMENT DIVISION.
       CONFIGURATION SECTION.
       OBJECT-COMPUTER. X86-64.
       INPUT-OUTPUT SECTION.
       FILE-CONTROL.
           SELECT WS-FIL-EMT45 ASSIGN TO "COBRAND-00000042-22.DAT".
           SELECT WS-SRT-PHM34 ASSIGN TO "COBRAND-00000042-22S.SRT".
           SELECT WS-SIN-XSK58 ASSIGN TO "COBRAND-00000042-22IN.DAT".
           SELECT WS-SOU-TTZ93 ASSIGN TO "COBRAND-00000042-22OUT.DAT".
       DATA DIVISION.
       FILE SECTION.
       FD WS-FIL-EMT45.
       01 WS-REC-CYV5 PIC X(28).
       SD WS-SRT-PHM34.
       01 WS-SRCD-GKQ72 PIC X(20).
       FD WS-SIN-XSK58.
       01 WS-SRIN-QBE39 PIC X(20).
       FD WS-SOU-TTZ93.
       01 WS-SROUT-GCD84 PIC X(20).
       WORKING-STORAGE SECTION.
            01 WS-NUM-FPW64 PIC S9(4)V999 VALUE -3741.764.
            01 WS-NUM-MAV93 PIC 999999 VALUE 447403.
               88 WS-CND-UFH57 VALUE 32.
            01 WS-NUM-ADN46 PIC S9(4) PACKED-DECIMAL VALUE -4777.
               88 WS-CND-YQU87 VALUE 0 THRU 4.
            01 WS-NUM-CJH45 PIC S9(2) VALUE 8.
            01 WS-NUM-XYY42 PIC 9999 PACKED-DECIMAL VALUE 1002.
            01 WS-CTR-EPB21 PIC 9(5) VALUE 0.
            01 WS-CTR-YSR32 PIC 9(5) VALUE 0.
            01 WS-CTR-ENF56 PIC 9(5) VALUE 0.
            01 WS-TXT-LAZ79 PIC X(12) VALUE "QTY".
            01 WS-TXT-XLF3 PIC X(20) VALUE "LINE".
            01 WS-GRP-PWF98.
               05 WS-ROW-XRH48 OCCURS 4 TIMES.
                  10 WS-ARR-UUV99-ITEM PIC 9(4).
                  10 FILLER PIC X(5).
            01 WS-SUB-KZK88 PIC 9(3) VALUE 0.
            01 WS-EOF-GMV75 PIC 9 VALUE 0.
       PROCEDURE DIVISION.
        MAIN-SECT SECTION.
            PERFORM VARYING WS-SUB-KZK88 FROM 1 BY 2 UNTIL WS-SUB-KZK88
                    > 4
                SET WS-CND-YQU87 TO TRUE
            END-PERFORM
            IF WS-NUM-FPW64 IS GREATER THAN WS-NUM-MAV93
                MOVE "ACCOUNT" TO WS-TXT-XLF3
                INSPECT WS-TXT-XLF3 TALLYING WS-NUM-FPW64 FOR ALL "7"
                ELSE
                ADD 5884 TO WS-NUM-ADN46 GIVING WS-NUM-FPW64
                DISPLAY WS-NUM-CJH45
            END-IF
            COMPUTE WS-NUM-CJH45 = WS-NUM-FPW64.
            PERFORM UNTIL WS-CTR-EPB21 > 2
                PERFORM P01-LOGIC
                PERFORM UNTIL WS-CTR-YSR32 > 3
                    COMPUTE WS-NUM-FPW64 = (411 + 1 - WS-NUM-XYY42)
                    ADD 1 TO WS-CTR-YSR32
                END-PERFORM
                STRING WS-TXT-XLF3 DELIMITED BY SIZE
                       "TAX" DELIMITED BY SIZE
                       INTO WS-TXT-LAZ79
                END-STRING
                ADD 1 TO WS-CTR-EPB21
            END-PERFORM
            OPEN OUTPUT WS-FIL-EMT45.
            MOVE "BATCH" TO WS-REC-CYV5.
            WRITE WS-REC-CYV5.
            CLOSE WS-FIL-EMT45.
            OPEN INPUT WS-FIL-EMT45.
            MOVE 0 TO WS-EOF-GMV75.
            READ WS-FIL-EMT45
                AT END MOVE 1 TO WS-EOF-GMV75
            END-READ
            IF WS-EOF-GMV75 = 0
                DISPLAY "REC: " WS-REC-CYV5
            END-IF
            CLOSE WS-FIL-EMT45.
            PERFORM VARYING WS-SUB-KZK88 FROM 1 BY 1 UNTIL WS-SUB-KZK88
                    > 4
                INSPECT WS-TXT-LAZ79 TALLYING WS-NUM-MAV93 FOR ALL "B"
            END-PERFORM
            IF WS-TXT-XLF3 IS EQUAL TO "ORDER"
                SET WS-CND-UFH57 TO TRUE
                UNSTRING WS-TXT-LAZ79 DELIMITED BY ALL "P"
                       INTO WS-TXT-LAZ79 WS-TXT-XLF3
                END-UNSTRING
                OPEN OUTPUT WS-SIN-XSK58
                MOVE "AMOUNT" TO WS-SRIN-QBE39
                WRITE WS-SRIN-QBE39
                MOVE "FLAG" TO WS-SRIN-QBE39
                WRITE WS-SRIN-QBE39
                CLOSE WS-SIN-XSK58
                SORT WS-SRT-PHM34 ASCENDING KEY WS-SRCD-GKQ72 USING
                        WS-SIN-XSK58 GIVING WS-SOU-TTZ93
            END-IF.
        S01-SECT SECTION.
        P01-LOGIC.
            EVALUATE WS-NUM-CJH45
                WHEN 0
                    MOVE "RECORD" TO WS-TXT-XLF3
                WHEN 5
                    MOVE "LINE" TO WS-TXT-XLF3
                WHEN OTHER
                    MOVE WS-TXT-XLF3 TO WS-TXT-XLF3
            END-EVALUATE
            DISPLAY 5 7641.
            COMPUTE WS-NUM-XYY42 = (87 / 11) * WS-CTR-EPB21 + 438.
        P02-LOGIC.
            DIVIDE WS-NUM-ADN46 BY 78 GIVING WS-NUM-MAV93.
            IF WS-NUM-CJH45 < WS-NUM-ADN46
                MOVE -8841 TO WS-NUM-ADN46
                PERFORM VARYING WS-SUB-KZK88 FROM 1 BY 2 UNTIL
                        WS-SUB-KZK88 > 4
                    PERFORM UNTIL WS-CTR-ENF56 > 3
                        COMPUTE WS-NUM-CJH45 =
                                WS-ARR-UUV99-ITEM(WS-SUB-KZK88) +
                                WS-ARR-UUV99-ITEM(WS-SUB-KZK88) / 2768
                        ADD 1 TO WS-CTR-ENF56
                    END-PERFORM
                    SUBTRACT 8739 FROM WS-NUM-FPW64
                    IF WS-NUM-FPW64 > 9791
                        DISPLAY "PRICE" WS-CTR-ENF56
                        DISPLAY 7 80
                        MOVE "ACCOUNT" TO WS-TXT-XLF3
                    END-IF
                END-PERFORM
                COMPUTE WS-NUM-FPW64 = 502
            END-IF.
        P02-EXIT.
            EXIT.
        P03-LOGIC.
            OPEN OUTPUT WS-FIL-EMT45.
            MOVE "RATE" TO WS-REC-CYV5.
            WRITE WS-REC-CYV5.
            CLOSE WS-FIL-EMT45.
            OPEN INPUT WS-FIL-EMT45.
            MOVE 0 TO WS-EOF-GMV75.
            READ WS-FIL-EMT45
                AT END MOVE 1 TO WS-EOF-GMV75
            END-READ
            IF WS-EOF-GMV75 = 0
                DISPLAY "REC: " WS-REC-CYV5
            END-IF
            CLOSE WS-FIL-EMT45.
            IF WS-NUM-FPW64 <= WS-NUM-CJH45 AND WS-NUM-ADN46 =
                    WS-NUM-CJH45
                OPEN OUTPUT WS-FIL-EMT45
                MOVE "AMOUNT" TO WS-REC-CYV5
                WRITE WS-REC-CYV5
                CLOSE WS-FIL-EMT45
                OPEN INPUT WS-FIL-EMT45
                MOVE 0 TO WS-EOF-GMV75
                READ WS-FIL-EMT45
                    AT END MOVE 1 TO WS-EOF-GMV75
                END-READ
                IF WS-EOF-GMV75 = 0
                    DISPLAY "REC: " WS-REC-CYV5
                END-IF
                CLOSE WS-FIL-EMT45
                UNSTRING WS-TXT-XLF3 DELIMITED BY ALL "S"
                       INTO WS-TXT-LAZ79 WS-TXT-XLF3
                END-UNSTRING
            END-IF
            MOVE WS-NUM-MAV93 TO WS-NUM-ADN46.
            IF WS-NUM-ADN46 > 81
                EVALUATE WS-NUM-XYY42
                    WHEN 16
                        ADD WS-CTR-EPB21 TO WS-NUM-XYY42
                    WHEN 32
                        MOVE WS-NUM-FPW64 TO WS-NUM-MAV93
                    WHEN OTHER
                        DISPLAY WS-NUM-MAV93 20
                END-EVALUATE
            END-IF
        *> known-bad input
            IF WS-NUM-MAV93 IS GREATER THAN WS-NUM-CJH45
                PERFORM VARYING WS-SUB-KZK88 FROM 1 BY 1 UNTIL
                        WS-SUB-KZK88 > 4
                    MOVE 6833.428 TO WS-NUM-FPW64
                END-PERFORM
            END-IF.
        PROGRAM-DONE SECTION.
            STOP RUN.
