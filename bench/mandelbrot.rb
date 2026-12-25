# The cost of the `Float` check: addition and multiplication in a loop.
def point(cx, cy)
  x = 0.0
  y = 0.0
  i = 0
  while i < 200
    xx = x * x
    yy = y * y
    return i if xx + yy > 4.0
    y = 2.0 * x * y + cy
    x = xx - yy + cx
    i += 1
  end
  i
end

total = 0
row = 0
while row < 1500
  col = 0
  while col < 1500
    cx = col.to_f * 3.0 / 1500.0 - 2.0
    cy = row.to_f * 3.0 / 1500.0 - 1.5
    total += point(cx, cy)
    col += 1
  end
  row += 1
end
puts total
