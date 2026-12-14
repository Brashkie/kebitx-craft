! Light of a 48 x 128 x 48 region, one level at a time and 48 cells at once.
!
! Light has 16 levels, so instead of numbers there is a bit per cell that
! says "at least L". A cell has it if
!   - the sun reaches it from above with L left, or it is a lamp of L or more;
!   - or a neighbour is at least L + 1 + (what the cell absorbs: 0, 1 or 2).
! From L = 15 down each level only needs the three before it: one pass each,
! no queue, and the result is the same a flood gives.
!
! Only rows z = 14..33 (all x, all y) are read afterwards: the centre column,
! its border and the LOD window. A bit of level L reaches at most L - 1 rows
! away, so level L is worked out only on the rows that can still reach them,
! and the levels are summed up only there; the other rows are left as they
! are. Round 30: x1.3 faster than over all 48 rows.
!
! Fortran won language-competition round 23: x20 over the flood with a queue
! in C it replaced. With this same formula Zig and C are within 1 %, ASM
! within 5 %, and Rust takes x1.6. Built twice on x86-64 (WIDE is with
! AVX2), and once more for any CPU (PORT: ARM64, and the tests).
#ifdef WIDE
#define SYMBOL "kbx_flood_avx2"
#elif defined(PORT)
#define SYMBOL "kbx_flood_port"
#else
#define SYMBOL "kbx_flood_sse41"
#endif

! Words are rows of cells along x: (z, y), with one row of margin all round.
! absorbs(:,:,k): open cells that absorb k. lamps: cell + level * 2**24.
! level: the light, as 4 planes of bits. work: scratch.
subroutine flood(absorbs, top, sun, lamps, n, level, work) bind(C, name=SYMBOL)
  use iso_c_binding, only: c_int32_t, c_int64_t
  implicit none
  integer(c_int64_t), intent(in) :: absorbs(0:49, -1:128, 0:2)
  integer(c_int32_t), value :: top, sun, n
  integer(c_int32_t), intent(in) :: lamps(n)
  integer(c_int64_t), intent(inout) :: level(0:49, -1:128, 0:3), work(0:49, -1:128, 0:6)
  integer(c_int64_t) :: s
  integer :: l, y, z, k, cell, swap
  ! Rows (z, with the margin: 1..48) worked out at this level: lit, and next to lit.
  integer :: ls, le, ns, ne
  ! Where in `work` is what the last levels left: direct sun (d), light
  ! next to a cell (b), and the cells lit so far.
  integer :: d0, d1, d2, b0, b1, b2
  integer, parameter :: lit = 6

  work(:, -1:top+1, :) = 0
  level(:, -1:top+1, :) = 0
  if (sun /= 0) work(:, top+1, lit) = -1_c_int64_t
  d0 = 0; d1 = 1; d2 = 2; b0 = 3; b1 = 4; b2 = 5
  do l = 15, 1, -1
    ls = max(1, 16 - l); le = min(48, 33 + l)
    ns = max(1, 17 - l); ne = min(48, 32 + l)
    if (l == 1) ne = 0
    swap = d2; d2 = d1; d1 = d0; d0 = swap
    if (sun /= 0) then
      work(:, top+1, d0) = -1_c_int64_t
      do y = top, 0, -1
        !GCC$ ivdep
        do z = ls, le
          s = ior(ior(iand(absorbs(z, y, 0), work(z, y+1, d0)), iand(absorbs(z, y, 1), work(z, y+1, d1))), &
                  iand(absorbs(z, y, 2), work(z, y+1, d2)))
          work(z, y, d0) = s
          work(z, y, lit) = ior(ior(ior(work(z, y, lit), s), iand(absorbs(z, y, 0), work(z, y, b0))), &
                                ior(iand(absorbs(z, y, 1), work(z, y, b1)), iand(absorbs(z, y, 2), work(z, y, b2))))
        end do
      end do
    else
      do y = 0, top
        !GCC$ ivdep
        do z = ls, le
          work(z, y, lit) = ior(ior(work(z, y, lit), iand(absorbs(z, y, 0), work(z, y, b0))), &
                                ior(iand(absorbs(z, y, 1), work(z, y, b1)), iand(absorbs(z, y, 2), work(z, y, b2))))
        end do
      end do
    end if
    do k = 1, n
      if (ishft(lamps(k), -24) >= l) then
        cell = iand(lamps(k), int(z'FFFFFF'))
        z = mod(cell / 48, 48) + 1
        y = cell / 2304
        work(z, y, lit) = ibset(work(z, y, lit), mod(cell, 48))
      end if
    end do
    swap = b2; b2 = b1; b1 = b0; b0 = swap
    do y = 0, top
      !GCC$ ivdep
      do z = ns, ne
        work(z, y, b0) = ior(ior(ior(shiftl(work(z, y, lit), 1), shiftr(work(z, y, lit), 1)), &
                                 ior(work(z-1, y, lit), work(z+1, y, lit))), ior(work(z, y-1, lit), work(z, y+1, lit)))
      end do
      ! "At least L" for every L, added up: the number itself, in binary.
      level(15:34, y, 0) = ieor(level(15:34, y, 0), work(15:34, y, lit))
      if (iand(l, 1) == 0) level(15:34, y, 1) = ieor(level(15:34, y, 1), work(15:34, y, lit))
      if (iand(l, 3) == 0) level(15:34, y, 2) = ieor(level(15:34, y, 2), work(15:34, y, lit))
      if (l == 8) level(15:34, y, 3) = ieor(level(15:34, y, 3), work(15:34, y, lit))
    end do
  end do
end subroutine
